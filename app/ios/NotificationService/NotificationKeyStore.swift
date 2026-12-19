import Foundation
import Security

/// What the notification service extension needs to say who sent what,
/// kept in the keychain shared by the app and the extension. Compiled into
/// both targets (Runner writes, NotificationService reads).
///
/// One generic password item:
/// * access group: the App Group (`FBAppGroup` in each target's Info.plist,
///   `group.app.ferrybeam` / `group.app.ferrybeam.dev`). App groups double
///   as keychain access groups, and only apps of our team signed with that
///   group can use it, so nothing else can read or plant the item;
/// * `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`, like the identity
///   KEK (`Runner/KeyVault.swift`): pushes that arrive before the first
///   unlock after a restart get the generic text; never synchronised to
///   iCloud or restored onto another phone;
/// * value: JSON `{"me": "<hex>", "key": "<base64>", "names": {"<hex>": "<name>"}}`.
///   `key` is the core's `envelope_open_key`: it decrypts envelopes for this
///   device. It is also the Ed25519 signing scalar (it can sign as this
///   device), so it gets the same protection as the identity KEK and must
///   never be moved to the shared container, UserDefaults or logs. The
///   device's identity key stays
///   where it was (sealed by the KEK in the app's own access group).
enum NotificationKeyStore {
  struct Keys {
    /// This device's id (32 bytes).
    var me: Data
    var openKey: Data
    /// Device id (lower case hex) → name, for every other member.
    var names: [String: String]
  }

  private static let service = "app.ferrybeam.notification-keys"
  private static let account = "v1"

  private static var group: String? {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "FBAppGroup") as? String,
      group.hasPrefix("group.")
    else { return nil }
    return group
  }

  private static func query(group: String) -> [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: account,
      kSecAttrAccessGroup: group,
      kSecAttrSynchronizable: kCFBooleanFalse as Any,
      kSecUseDataProtectionKeychain: true,
    ]
  }

  /// Stores the keys; returns an error description on failure.
  static func save(me: String, openKey: Data, names: [String: String]) -> String? {
    guard let group = group else { return "FBAppGroup missing" }
    guard Data(hex: me)?.count == 32, openKey.count == 32 else { return "bad keys" }
    let value: [String: Any] = [
      "me": me.lowercased(), "key": openKey.base64EncodedString(), "names": names,
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: value) else {
      return "cannot encode"
    }
    let base = query(group: group)
    let update: [CFString: Any] = [
      kSecValueData: data,
      kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
    ]
    var status = SecItemUpdate(base as CFDictionary, update as CFDictionary)
    if status == errSecItemNotFound {
      var add = base
      add[kSecAttrLabel] = "FerryBeam notification keys"
      for (k, v) in update { add[k] = v }
      status = SecItemAdd(add as CFDictionary, nil)
    }
    guard status == errSecSuccess else { return "keychain write failed: \(status)" }
    return nil
  }

  /// The stored keys; nil when there are none or they cannot be read (for
  /// example before the first unlock after a restart).
  static func load() -> Keys? {
    guard let group = group else { return nil }
    var q = query(group: group)
    q[kSecReturnData] = true
    q[kSecMatchLimit] = kSecMatchLimitOne
    var out: CFTypeRef?
    guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess,
      let data = out as? Data,
      let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
      let me = (json["me"] as? String).flatMap({ Data(hex: $0) }), me.count == 32,
      let key = (json["key"] as? String).flatMap({ Data(base64Encoded: $0) }), key.count == 32,
      let names = json["names"] as? [String: String]
    else { return nil }
    return Keys(me: me, openKey: key, names: names)
  }
}

extension Data {
  var hexString: String { map { String(format: "%02x", $0) }.joined() }

  /// Lower or upper case hex; nil for anything else.
  init?(hex: String) {
    guard hex.count % 2 == 0 else { return nil }
    var out = Data(capacity: hex.count / 2)
    var i = hex.startIndex
    while i < hex.endIndex {
      let j = hex.index(i, offsetBy: 2)
      guard let byte = UInt8(hex[i..<j], radix: 16) else { return nil }
      out.append(byte)
      i = j
    }
    self = out
  }
}
