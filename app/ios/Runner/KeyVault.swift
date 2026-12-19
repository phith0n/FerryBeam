import Foundation
import Security

/// Keeps the key-encryption key (KEK) that seals the device identity key.
///
/// The KEK is 32 random bytes stored as a generic password in the iOS
/// keychain. Swift hands it to Dart, Dart to Rust (`rust/src/keys.rs`, the
/// same `sealed` scheme as Android and macOS), which seals the identity key
/// with it, so `identity.key` on disk is useless without this phone's
/// keychain. Without the KEK the node does not start (`keychain_unavailable`);
/// there is no fallback to an unprotected key file.
///
/// The item:
/// * is `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`: readable once the
///   phone has been unlocked after boot (so transfers that finish in the
///   background still work), never synchronised to iCloud Keychain, and not
///   restored onto another phone from a backup;
/// * lives in FerryBeam's own access group, `<team>.<bundle identifier>`
///   (`FBKeychainAccessGroup` in Info.plist, filled in by Xcode), named
///   explicitly in every query. iOS only lets a program use the access groups
///   its signed entitlements list, and only a provisioning profile of our team
///   can grant `<team>.app.ferrybeam`, so no other developer's app can read,
///   write or plant this item;
/// * has its service name derived from the bundle identifier, so the
///   test-hooks build (`app.ferrybeam.dev`, its own access group anyway) never
///   touches the real item.
///
/// Why this is much shorter than `macos/Runner/KeyVault.swift`: on macOS the
/// item is in a file keychain (the login keychain), which any program of the
/// same user can open; there FerryBeam has to check access lists, partition
/// IDs and keep the keychain from showing password prompts. iOS has only the
/// data protection keychain, where isolation between apps is enforced by the
/// system through access groups, items carry no access lists or partitions,
/// and items without access control never show UI. None of the macOS checks
/// has anything to check here, so the two files share no code.
///
/// Anything other than "the item does not exist" is treated as "keychain
/// unavailable": FerryBeam never replaces a KEK it could not read.
enum KeyVault {
  private static let account = "v1"
  private static let keyBytes = 32

  enum Failure: Error, CustomStringConvertible {
    case keychain(String, OSStatus)
    case refused(String)
    case random(OSStatus)
    case configuration(String)

    var description: String {
      switch self {
      case let .keychain(step, status):
        let text = SecCopyErrorMessageString(status, nil) as String? ?? "unknown"
        return "keychain \(step) failed: \(status) (\(text))"
      case let .refused(why):
        return "stored key-encryption key refused: \(why)"
      case let .random(status):
        return "random generator failed: \(status)"
      case let .configuration(why):
        return "keychain configuration: \(why)"
      }
    }
  }

  private static let lock = NSLock()

  /// The KEK, created on first use.
  static func keyEncryptionKey() throws -> Data {
    lock.lock()
    defer { lock.unlock() }
    let bundleID = Bundle.main.bundleIdentifier ?? ""
    guard !bundleID.isEmpty else { throw Failure.configuration("no bundle identifier") }
    let group = try accessGroup(bundleID: bundleID)
    let service = bundleID + ".identity-kek"
    if let existing = try read(service: service, group: group) { return existing }
    return try create(service: service, group: group)
  }

  /// `<team>.<bundle identifier>` from Info.plist. Refuses anything else, so
  /// a misconfigured build cannot end up in some other group.
  private static func accessGroup(bundleID: String) throws -> String {
    guard
      let group = Bundle.main.object(forInfoDictionaryKey: "FBKeychainAccessGroup") as? String
    else { throw Failure.configuration("FBKeychainAccessGroup missing") }
    let parts = group.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
    guard parts.count == 2, parts[0].count == 10,
      parts[0].allSatisfy({ $0.isASCII && ($0.isUppercase || $0.isNumber) }),
      String(parts[1]) == bundleID
    else { throw Failure.configuration("unexpected access group \(group)") }
    return group
  }

  private static func baseQuery(service: String, group: String) -> [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: account,
      kSecAttrAccessGroup: group,
      kSecAttrSynchronizable: kCFBooleanFalse as Any,
      kSecUseDataProtectionKeychain: true,
    ]
  }

  private static func read(service: String, group: String) throws -> Data? {
    var query = baseQuery(service: service, group: group)
    query[kSecReturnData] = true
    query[kSecReturnAttributes] = true
    query[kSecMatchLimit] = kSecMatchLimitOne
    var out: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &out)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess else { throw Failure.keychain("read", status) }
    guard let attributes = out as? [CFString: Any] else {
      throw Failure.refused("no attributes")
    }
    guard let data = attributes[kSecValueData] as? Data, data.count == keyBytes else {
      throw Failure.refused("wrong size")
    }
    guard attributes[kSecAttrAccessGroup] as? String == group else {
      throw Failure.refused("wrong access group")
    }
    // Only FerryBeam can write to its access group, so this would be an item
    // left by some earlier build. Refuse rather than silently accept a KEK
    // that may be synchronised or restorable elsewhere.
    guard
      attributes[kSecAttrAccessible] as? String
        == kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String
    else {
      throw Failure.refused("accessibility is \(attributes[kSecAttrAccessible] ?? "missing")")
    }
    return data
  }

  private static func create(service: String, group: String) throws -> Data {
    var bytes = [UInt8](repeating: 0, count: keyBytes)
    let rng = SecRandomCopyBytes(kSecRandomDefault, keyBytes, &bytes)
    guard rng == errSecSuccess else { throw Failure.random(rng) }
    let kek = Data(bytes)
    var add = baseQuery(service: service, group: group)
    add[kSecAttrAccessible] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
    add[kSecAttrLabel] = "FerryBeam identity key protection"
    add[kSecValueData] = kek
    let status = SecItemAdd(add as CFDictionary, nil)
    if status == errSecDuplicateItem {
      // Created in the meantime (cannot happen within this process because
      // of the lock); use what is there.
      guard let existing = try read(service: service, group: group) else {
        throw Failure.keychain("add", status)
      }
      return existing
    }
    guard status == errSecSuccess else { throw Failure.keychain("add", status) }
    return kek
  }
}
