import Foundation
import Security

/// Keeps the key-encryption key (KEK) that seals the device identity key.
///
/// The KEK is 32 random bytes stored as a generic password in the user's
/// login keychain. Swift hands it to Dart, Dart to Rust
/// (`rust/src/keys.rs`, the same `sealed` scheme as Android's
/// `KeyVault.kt`), which seals the identity key with it, so
/// `identity.key` on disk is useless without this Mac's keychain.
///
/// Why the login keychain and not the data protection keychain (the
/// iOS-style one with access groups and `...ThisDeviceOnly`): on macOS a
/// program may only use the latter when its access group is authorized by a
/// provisioning profile. Builds signed with the plain development
/// certificate have none, and the keychain answers -34018
/// (errSecMissingEntitlement). Moving there once a Developer ID profile
/// exists is described in docs/development/platform-notes.md (macOS).
///
/// The item is only trusted when all of these hold (anything else: the KEK
/// is "unavailable" and the node does not start; a new KEK is created only
/// when the item is definitely missing from the login keychain):
/// * It lives in the login keychain, opened by path from the user record
///   (not `$HOME`, not the default keychain, not the search list, all of
///   which the same user can change). Another keychain added to the search
///   list cannot stand in for it.
/// * Every access-control entry that can decrypt it trusts exactly one
///   program, and that program's code requirement is FerryBeam's own
///   designated requirement.
/// * Its partition list exists and is exactly `teamid:<FerryBeam's team>`,
///   with the team read from this process's own signature. Items in
///   old-format keychains or created by other programs do not have that.
/// * No keychain call may show UI: interaction is switched off for the
///   process while FerryBeam talks to the keychain (file keychains ignore
///   `kSecUseAuthenticationUIFail`), so a planted item cannot make macOS ask
///   the user for their password on FerryBeam's behalf.
///
/// The service name comes from the bundle identifier, so the test-hooks
/// build (`app.ferrybeam.dev`) never touches the real item.
enum KeyVault {
  private static let account = "v1"
  private static let keyBytes = 32

  enum Failure: Error, CustomStringConvertible {
    case keychain(String, OSStatus)
    case refused(String)
    case random(OSStatus)
    case signature(String)

    var description: String {
      switch self {
      case let .keychain(step, status):
        let text = SecCopyErrorMessageString(status, nil) as String? ?? "unknown"
        return "keychain \(step) failed: \(status) (\(text))"
      case let .refused(why):
        return "stored key-encryption key refused: \(why)"
      case let .random(status):
        return "random generator failed: \(status)"
      case let .signature(why):
        return "own code signature unusable: \(why)"
      }
    }
  }

  private static let lock = NSLock()

  /// The KEK, created on first use.
  ///
  /// The app always calls this without arguments. The parameters exist for
  /// the keychain test program only (a throwaway keychain file instead of
  /// the login keychain, and its own service name).
  static func keyEncryptionKey(keychainPath: String? = nil, service: String? = nil) throws -> Data {
    lock.lock()
    defer { lock.unlock() }
    return try withoutKeychainUI {
      let me = try OwnSignature.current()
      let login = try LoginKeychain.open(path: keychainPath)
      let service = service ?? (Bundle.main.bundleIdentifier ?? "app.ferrybeam") + ".identity-kek"
      if let existing = try read(service: service, in: login, me: me) { return existing }
      return try create(service: service, in: login, me: me)
    }
  }

  // MARK: Keychain calls

  private static func baseQuery(_ service: String) -> [String: Any] {
    return [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecAttrSynchronizable as String: false,
      kSecUseAuthenticationUI as String: kSecUseAuthenticationUIFail,
    ]
  }

  private static func read(service: String, in login: LoginKeychain, me: OwnSignature) throws
    -> Data?
  {
    var query = baseQuery(service)
    query[kSecMatchSearchList as String] = [login.keychain]
    query[kSecReturnData as String] = true
    query[kSecReturnRef as String] = true
    query[kSecReturnAttributes as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var result: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &result)
    switch status {
    case errSecSuccess:
      break
    case errSecItemNotFound:
      return nil
    default:
      // Including errSecAuthFailed / errSecInteractionNotAllowed: the item
      // exists but FerryBeam is not trusted with it. Never "missing".
      throw Failure.keychain("read", status)
    }
    guard let item = result as? [String: Any],
      let data = item[kSecValueData as String] as? Data,
      let ref = item[kSecValueRef as String]
    else { throw Failure.refused("no data") }
    let keychainItem = ref as! SecKeychainItem
    try login.check(contains: keychainItem)
    try checkAccess(keychainItem, me: me)
    guard data.count == keyBytes else { throw Failure.refused("\(data.count) bytes") }
    return data
  }

  private static func create(service: String, in login: LoginKeychain, me: OwnSignature) throws
    -> Data
  {
    var bytes = Data(count: keyBytes)
    let status = bytes.withUnsafeMutableBytes {
      SecRandomCopyBytes(kSecRandomDefault, keyBytes, $0.baseAddress!)
    }
    guard status == errSecSuccess else { throw Failure.random(status) }

    var add = baseQuery(service)
    add.removeValue(forKey: kSecUseAuthenticationUI as String)
    add[kSecUseKeychain as String] = login.keychain
    add[kSecValueData as String] = bytes
    add[kSecAttrLabel as String] = "FerryBeam device key protection"
    add[kSecAttrDescription as String] = "FerryBeam"
    // Default access: only the calling program is trusted, and the keychain
    // tags the item with the caller's team (partition list).
    let added = SecItemAdd(add as CFDictionary, nil)
    switch added {
    case errSecSuccess:
      // Read it back through the same checks, so a key is only ever used
      // the way a later start will see it.
      guard let stored = try read(service: service, in: login, me: me), stored == bytes else {
        throw Failure.refused("could not read back the new key")
      }
      return stored
    case errSecDuplicateItem:
      // Another FerryBeam process won the race (or an item FerryBeam could
      // not see a moment ago appeared): use it only if it passes the checks.
      if let existing = try read(service: service, in: login, me: me) { return existing }
      throw Failure.keychain("read after duplicate", added)
    default:
      throw Failure.keychain("add", added)
    }
  }

  // MARK: Access checks

  /// Decrypting entries must each trust exactly FerryBeam; the partition
  /// list must be exactly FerryBeam's team.
  @available(macOS, deprecated: 10.10)
  private static func checkAccess(_ item: SecKeychainItem, me: OwnSignature) throws {
    var access: SecAccess?
    var status = SecKeychainItemCopyAccess(item, &access)
    guard status == errSecSuccess, let access = access else {
      throw Failure.keychain("copy access", status)
    }

    let decrypting =
      SecAccessCopyMatchingACLList(access, kSecACLAuthorizationDecrypt) as? [SecACL] ?? []
    guard !decrypting.isEmpty else { throw Failure.refused("no decrypt access entry") }
    for acl in decrypting {
      var apps: CFArray?
      var description: CFString?
      var prompt = SecKeychainPromptSelector()
      status = SecACLCopyContents(acl, &apps, &description, &prompt)
      guard status == errSecSuccess else { throw Failure.keychain("read access entry", status) }
      guard let list = apps as? [SecTrustedApplication] else {
        throw Failure.refused("open to every program")
      }
      guard list.count == 1 else { throw Failure.refused("trusted by \(list.count) programs") }
      try checkIsSelf(list[0], me: me)
    }

    let partitionEntries =
      SecAccessCopyMatchingACLList(access, kSecACLAuthorizationPartitionID) as? [SecACL] ?? []
    var partitions: [String] = []
    for acl in partitionEntries {
      var apps: CFArray?
      var description: CFString?
      var prompt = SecKeychainPromptSelector()
      status = SecACLCopyContents(acl, &apps, &description, &prompt)
      guard status == errSecSuccess, let text = description as String?,
        let list = partitionList(text)
      else { throw Failure.refused("unreadable partition list") }
      partitions += list
    }
    guard partitions == ["teamid:\(me.teamID)"] else {
      throw Failure.refused(
        partitions.isEmpty ? "no partition list" : "partition list \(partitions)")
    }
  }

  /// The one trusted program must be this program: its code requirement is
  /// byte-for-byte FerryBeam's own designated requirement.
  /// `SecTrustedApplicationCopyRequirement` is exported by Security.framework
  /// (it is in the SDK's Security.tbd; `security dump-keychain -a` prints
  /// its result) but not declared in the public headers, hence `dlsym`. If
  /// it is ever missing, the item is refused (fail closed).
  @available(macOS, deprecated: 10.10)
  private static func checkIsSelf(_ app: SecTrustedApplication, me: OwnSignature) throws {
    guard let copyRequirement = copyRequirementFunction else {
      throw Failure.refused("cannot read the trusted program's requirement on this macOS")
    }
    var requirement: Unmanaged<SecRequirement>?
    let status = copyRequirement(app, &requirement)
    guard status == errSecSuccess, let requirement = requirement?.takeRetainedValue(),
      OwnSignature.data(of: requirement) == me.requirementData
    else { throw Failure.refused("trusted program is not FerryBeam") }
  }

  private typealias CopyRequirement = @convention(c) (
    SecTrustedApplication, UnsafeMutablePointer<Unmanaged<SecRequirement>?>
  ) -> OSStatus

  private static let copyRequirementFunction: CopyRequirement? = {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2),
      "SecTrustedApplicationCopyRequirement")
    else { return nil }
    return unsafeBitCast(symbol, to: CopyRequirement.self)
  }()

  /// The partition entry's description is a hex-encoded XML property list
  /// `{Partitions = [...]}`.
  private static func partitionList(_ hex: String) -> [String]? {
    let chars = Array(hex.utf8)
    guard !chars.isEmpty, chars.count % 2 == 0 else { return nil }
    var bytes = [UInt8]()
    bytes.reserveCapacity(chars.count / 2)
    var i = 0
    while i < chars.count {
      guard let byte = UInt8(String(decoding: chars[i..<i + 2], as: UTF8.self), radix: 16) else {
        return nil
      }
      bytes.append(byte)
      i += 2
    }
    guard
      let plist = try? PropertyListSerialization.propertyList(from: Data(bytes), format: nil),
      let dict = plist as? [String: Any]
    else { return nil }
    return dict["Partitions"] as? [String]
  }

  /// Runs [body] with keychain UI switched off (and restores the previous
  /// setting).
  ///
  /// `SecKeychainSetUserInteractionAllowed` is a process-wide switch, not a
  /// per-call option: while it is off, every keychain call in FerryBeam's
  /// process, from any thread, fails instead of asking the user. Today
  /// KeyVault is the only keychain user and holds `lock` for the whole
  /// stretch. Anything added later that uses the keychain (a plugin, a
  /// sign-in feature) must either never need UI or coordinate with this
  /// lock, or it may fail intermittently while FerryBeam starts.
  @available(macOS, deprecated: 10.10)
  private static func withoutKeychainUI<T>(_ body: () throws -> T) throws -> T {
    var previous: DarwinBoolean = true
    let status = SecKeychainGetUserInteractionAllowed(&previous)
    guard status == errSecSuccess else { throw Failure.keychain("query UI setting", status) }
    let off = SecKeychainSetUserInteractionAllowed(false)
    guard off == errSecSuccess else { throw Failure.keychain("switch UI off", off) }
    defer { SecKeychainSetUserInteractionAllowed(previous.boolValue) }
    return try body()
  }
}

/// The user's login keychain, by path from the user database.
private struct LoginKeychain {
  let keychain: SecKeychain
  let path: String

  @available(macOS, deprecated: 10.10)
  static func open(path override: String? = nil) throws -> LoginKeychain {
    guard let user = getpwuid(getuid()), let home = user.pointee.pw_dir else {
      throw KeyVault.Failure.refused("no home directory for this user")
    }
    let path = override ?? String(cString: home) + "/Library/Keychains/login.keychain-db"
    var keychain: SecKeychain?
    var status = SecKeychainOpen(path, &keychain)
    guard status == errSecSuccess, let keychain = keychain else {
      throw KeyVault.Failure.keychain("open login keychain", status)
    }
    // SecKeychainOpen succeeds for a missing file; this does not.
    var state = SecKeychainStatus()
    status = SecKeychainGetStatus(keychain, &state)
    guard status == errSecSuccess else {
      throw KeyVault.Failure.keychain("login keychain status", status)
    }
    return LoginKeychain(keychain: keychain, path: Self.canonical(path))
  }

  /// The item must come from this keychain file.
  @available(macOS, deprecated: 10.10)
  func check(contains item: SecKeychainItem) throws {
    var owner: SecKeychain?
    var status = SecKeychainItemCopyKeychain(item, &owner)
    guard status == errSecSuccess, let owner = owner else {
      throw KeyVault.Failure.keychain("item keychain", status)
    }
    var length = UInt32(PATH_MAX)
    var buffer = [CChar](repeating: 0, count: Int(PATH_MAX) + 1)
    status = SecKeychainGetPath(owner, &length, &buffer)
    guard status == errSecSuccess else { throw KeyVault.Failure.keychain("item keychain path", status) }
    let ownerPath = Self.canonical(String(cString: buffer))
    guard ownerPath == path else {
      throw KeyVault.Failure.refused("item is not in the login keychain")
    }
  }

  private static func canonical(_ path: String) -> String {
    URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
  }
}

/// This process's own code signature: designated requirement and team.
struct OwnSignature: @unchecked Sendable {
  let requirement: SecRequirement
  let requirementData: Data
  let teamID: String

  /// Computed once (static lets are initialized thread-safely).
  private static let cached: Result<OwnSignature, Error> = Result { try load() }

  static func current() throws -> OwnSignature { try cached.get() }

  private static func load() throws -> OwnSignature {
    var code: SecCode?
    var status = SecCodeCopySelf([], &code)
    guard status == errSecSuccess, let code = code else {
      throw KeyVault.Failure.signature("SecCodeCopySelf \(status)")
    }
    var staticCode: SecStaticCode?
    status = SecCodeCopyStaticCode(code, [], &staticCode)
    guard status == errSecSuccess, let staticCode = staticCode else {
      throw KeyVault.Failure.signature("SecCodeCopyStaticCode \(status)")
    }
    var requirement: SecRequirement?
    status = SecCodeCopyDesignatedRequirement(staticCode, [], &requirement)
    guard status == errSecSuccess, let requirement = requirement,
      let data = data(of: requirement)
    else { throw KeyVault.Failure.signature("designated requirement \(status)") }
    var info: CFDictionary?
    status = SecCodeCopySigningInformation(
      staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info)
    guard status == errSecSuccess,
      let team = (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String,
      !team.isEmpty
    else { throw KeyVault.Failure.signature("no team identifier") }
    return OwnSignature(requirement: requirement, requirementData: data, teamID: team)
  }

  static func data(of requirement: SecRequirement) -> Data? {
    var data: CFData?
    guard SecRequirementCopyData(requirement, [], &data) == errSecSuccess else { return nil }
    return data as Data?
  }
}
