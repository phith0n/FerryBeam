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
/// iOS-style one with `...ThisDeviceOnly` access groups): on macOS a
/// program may only use the latter when its access group is authorized by a
/// provisioning profile. Builds signed with the plain development
/// certificate have none, and the keychain answers -34018
/// (errSecMissingEntitlement). See docs/app.md (macOS) for the move once a
/// Developer ID profile exists.
///
/// Protection in the login keychain:
/// * The item's access list trusts only the program that created it
///   (FerryBeam, identified by its code signature, which stays the same
///   across rebuilds signed with the same certificate). Any other program
///   gets a system password prompt; the keychain also tags the item with
///   FerryBeam's team ID (partition list), which other teams cannot pass
///   without the user's password.
/// * FerryBeam never lets the keychain show a prompt
///   (`kSecUseAuthenticationUIFail`): if it is not trusted, it fails.
/// * An existing item is only used if every access-control entry that can
///   decrypt it trusts exactly one program. Since FerryBeam just read it
///   without a prompt, that program is FerryBeam. An item planted by
///   another program to make FerryBeam use a key it knows (open to all
///   programs, or to the planter as well) is refused.
/// * Not synchronizable, so it never goes to iCloud Keychain.
///
/// A new KEK is only created when the item is definitely missing; any other
/// keychain error is reported, never papered over (Rust then refuses to
/// start rather than keep the identity key unprotected).
enum KeyVault {
  private static let service = "app.ferrybeam.identity-kek"
  private static let account = "v1"
  private static let keyBytes = 32

  enum Failure: Error, CustomStringConvertible {
    case keychain(String, OSStatus)
    case badItem(String)
    case random(OSStatus)

    var description: String {
      switch self {
      case let .keychain(step, status):
        let text = SecCopyErrorMessageString(status, nil) as String? ?? "unknown"
        return "keychain \(step) failed: \(status) (\(text))"
      case let .badItem(why):
        return "stored key-encryption key refused: \(why)"
      case let .random(status):
        return "random generator failed: \(status)"
      }
    }
  }

  private static func baseQuery() -> [String: Any] {
    return [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccount as String: account,
      kSecAttrSynchronizable as String: false,
      kSecUseAuthenticationUI as String: kSecUseAuthenticationUIFail,
    ]
  }

  private static let lock = NSLock()

  /// The KEK, created on first use.
  static func keyEncryptionKey() throws -> Data {
    lock.lock()
    defer { lock.unlock() }
    if let existing = try read() { return existing }

    var bytes = Data(count: keyBytes)
    let status = bytes.withUnsafeMutableBytes {
      SecRandomCopyBytes(kSecRandomDefault, keyBytes, $0.baseAddress!)
    }
    guard status == errSecSuccess else { throw Failure.random(status) }

    var add = baseQuery()
    add.removeValue(forKey: kSecUseAuthenticationUI as String)
    add[kSecValueData as String] = bytes
    add[kSecAttrLabel as String] = "FerryBeam device key protection"
    add[kSecAttrDescription as String] = "FerryBeam"
    // Default access list: only the calling program (FerryBeam) is trusted.
    let added = SecItemAdd(add as CFDictionary, nil)
    switch added {
    case errSecSuccess:
      // Read it back through the same checks, so a key is only ever used
      // the way a later start will see it.
      guard let stored = try read(), stored == bytes else {
        throw Failure.badItem("could not read back the new key")
      }
      return stored
    case errSecDuplicateItem:
      // Another FerryBeam process (a second test instance) won the race.
      if let existing = try read() { return existing }
      throw Failure.keychain("read after duplicate", added)
    default:
      throw Failure.keychain("add", added)
    }
  }

  private static func read() throws -> Data? {
    var query = baseQuery()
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
      throw Failure.keychain("read", status)
    }
    guard let item = result as? [String: Any],
      let data = item[kSecValueData as String] as? Data,
      let ref = item[kSecValueRef as String]
    else { throw Failure.badItem("no data") }
    guard data.count == keyBytes else { throw Failure.badItem("\(data.count) bytes") }
    try checkAccess(ref as! SecKeychainItem)
    return data
  }

  /// Refuses an item whose decrypting access-control entries do not each
  /// trust exactly one program (see the type comment).
  @available(macOS, deprecated: 10.10)
  private static func checkAccess(_ item: SecKeychainItem) throws {
    var access: SecAccess?
    var status = SecKeychainItemCopyAccess(item, &access)
    guard status == errSecSuccess, let access = access else {
      throw Failure.keychain("copy access", status)
    }
    let acls = SecAccessCopyMatchingACLList(access, kSecACLAuthorizationDecrypt) as? [SecACL] ?? []
    guard !acls.isEmpty else { throw Failure.badItem("no decrypt access entry") }
    for acl in acls {
      var apps: CFArray?
      var description: CFString?
      var prompt = SecKeychainPromptSelector()
      status = SecACLCopyContents(acl, &apps, &description, &prompt)
      guard status == errSecSuccess else { throw Failure.keychain("read access entry", status) }
      guard let list = apps as? [SecTrustedApplication] else {
        throw Failure.badItem("open to every program")
      }
      guard list.count == 1 else {
        throw Failure.badItem("trusted by \(list.count) programs")
      }
    }
  }
}
