import CryptoKit
import Foundation

/// Opens a mailbox envelope embedded in a push and picks out what a
/// notification may show. A second implementation of the core's
/// `crates/ferrybeam-core/src/envelope.rs` (format version 4) and of the
/// message signature check in `msg.rs`, kept small for the notification
/// service extension (about 24 MB of memory, no Rust core in there).
///
/// Format: `0x04 || ephemeral X25519 public (32) || ChaCha20-Poly1305(parcel)`,
/// `shared = X25519(open key, ephemeral)`, `key = BLAKE3-derive-key("ferrybeam
/// envelope v4 key", shared || ephemeral || recipient Ed25519 public)`, nonce
/// all zero, associated data `"ferrybeam envelope v4" || recipient`. The
/// plaintext is the protobuf `Parcel { repeated SignedOp ops = 1; repeated
/// SignedMsg msgs = 2 }`; a message counts only when its Ed25519 signature
/// over `"ferrybeam/msg/1\0" || payload` verifies.
///
/// `crates/ferrybeam-core/tests/data/envelope-v4.json` is a fixture written
/// by the core; `check_opener.sh` runs this file against it on a Mac. The
/// core's test `envelope_fixture_still_opens` fails when the format changes,
/// and then this file has to change too.
///
/// Only Foundation and CryptoKit: the same file compiles for macOS.
enum EnvelopeOpener {
  /// One message from the envelope, as far as a notification needs it.
  struct Item: Equatable {
    enum Kind: Equatable {
      case text(String)
      case file(name: String)
      /// A retraction or a kind this code does not know: nothing to show.
      case other
    }
    var author: Data
    var toAll: Bool
    var kind: Kind
  }

  enum Failure: Error {
    case malformed
    case crypto
  }

  private static let version: UInt8 = 4
  private static let headerLength = 33
  private static let tagLength = 16
  private static let maxEnvelope = 16 * 1024
  private static let keyContext = "ferrybeam envelope v4 key"
  private static let aadPrefix = Data("ferrybeam envelope v4".utf8)
  private static let msgDomain = Data("ferrybeam/msg/1\0".utf8)

  /// Decrypts `envelope` for the device `me` (32-byte Ed25519 public key)
  /// with its `openKey` (`Node::envelope_open_key`) and returns the
  /// messages whose signatures verify and that name `me` as a recipient.
  static func open(_ envelope: Data, me: Data, openKey: Data) throws -> [Item] {
    let bytes = [UInt8](envelope)
    guard me.count == 32, openKey.count == 32,
      bytes.count >= headerLength + tagLength, bytes.count <= maxEnvelope,
      bytes[0] == version
    else { throw Failure.malformed }
    let ephemeral = Data(bytes[1..<headerLength])
    let shared: Data
    do {
      let secret = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: openKey)
      let peer = try Curve25519.KeyAgreement.PublicKey(rawRepresentation: ephemeral)
      shared = try secret.sharedSecretFromKeyAgreement(with: peer).withUnsafeBytes { Data($0) }
    } catch { throw Failure.crypto }
    guard shared.contains(where: { $0 != 0 }) else { throw Failure.crypto }

    let key = Blake3.deriveKey(context: keyContext, material: shared + ephemeral + me)
    let plain: Data
    do {
      let body = bytes[headerLength...]
      let box = try ChaChaPoly.SealedBox(
        nonce: ChaChaPoly.Nonce(data: Data(count: 12)),
        ciphertext: Data(body.dropLast(tagLength)),
        tag: Data(body.suffix(tagLength)))
      plain = try ChaChaPoly.open(box, using: SymmetricKey(data: key), authenticating: aadPrefix + me)
    } catch { throw Failure.crypto }

    var items: [Item] = []
    for (field, value) in try Proto.fields(plain) where field == 2 {
      guard case let .bytes(signed) = value, let item = verifiedMessage(signed, me: me) else {
        continue
      }
      items.append(item)
    }
    return items
  }

  /// A `SignedMsg` whose signature verifies, decoded; nil otherwise.
  private static func verifiedMessage(_ signed: Data, me: Data) -> Item? {
    guard let fields = try? Proto.fields(signed),
      let payload = fields.firstBytes(1), let signature = fields.firstBytes(2),
      let msg = try? Proto.fields(payload),
      let author = msg.firstBytes(2), author.count == 32,
      let publicKey = try? Curve25519.Signing.PublicKey(rawRepresentation: author),
      publicKey.isValidSignature(signature, for: msgDomain + payload)
    else { return nil }
    let recipients = msg.compactMap { field, value -> Data? in
      guard field == 4, case let .bytes(d) = value else { return nil }
      return d
    }
    guard recipients.contains(me) else { return nil }
    let toAll = msg.firstVarint(5) == 1
    let kind: Item.Kind
    if let body = msg.firstBytes(10) {
      guard let text = (try? Proto.fields(body))?.firstString(1) else { return nil }
      kind = .text(text)
    } else if let body = msg.firstBytes(11) {
      guard let fields = try? Proto.fields(body), let name = fields.firstString(1) else {
        return nil
      }
      kind = .file(name: name)
    } else {
      kind = .other
    }
    return Item(author: author, toAll: toAll, kind: kind)
  }
}

// MARK: - Protobuf (only what the parcel needs)

enum Proto {
  enum Value {
    case varint(UInt64)
    case bytes(Data)
    case fixed
  }

  /// The top-level fields of a message, in order. Throws on malformed input.
  static func fields(_ data: Data) throws -> [(Int, Value)] {
    let b = [UInt8](data)
    var i = 0
    var out: [(Int, Value)] = []
    func varint() throws -> UInt64 {
      var result: UInt64 = 0
      var shift: UInt64 = 0
      while true {
        guard i < b.count, shift < 64 else { throw EnvelopeOpener.Failure.malformed }
        let byte = b[i]
        i += 1
        result |= UInt64(byte & 0x7f) << shift
        if byte & 0x80 == 0 { return result }
        shift += 7
      }
    }
    while i < b.count {
      let tag = try varint()
      let field = Int(tag >> 3)
      guard field > 0 else { throw EnvelopeOpener.Failure.malformed }
      switch tag & 7 {
      case 0:
        out.append((field, .varint(try varint())))
      case 1, 5:
        let width = tag & 7 == 1 ? 8 : 4
        guard b.count - i >= width else { throw EnvelopeOpener.Failure.malformed }
        i += width
        out.append((field, .fixed))
      case 2:
        let length = try varint()
        guard length <= UInt64(b.count - i) else { throw EnvelopeOpener.Failure.malformed }
        out.append((field, .bytes(Data(b[i..<i + Int(length)]))))
        i += Int(length)
      default:
        throw EnvelopeOpener.Failure.malformed
      }
    }
    return out
  }
}

extension Array where Element == (Int, Proto.Value) {
  func firstBytes(_ field: Int) -> Data? {
    for (f, v) in self where f == field {
      if case let .bytes(d) = v { return d }
    }
    return nil
  }

  func firstString(_ field: Int) -> String? {
    firstBytes(field).flatMap { String(data: $0, encoding: .utf8) }
  }

  func firstVarint(_ field: Int) -> UInt64? {
    for (f, v) in self where f == field {
      if case let .varint(n) = v { return n }
    }
    return nil
  }
}

// MARK: - BLAKE3 (derive_key mode, single chunk: inputs up to 1024 bytes)

enum Blake3 {
  private static let iv: [UInt32] = [
    0x6A09_E667, 0xBB67_AE85, 0x3C6E_F372, 0xA54F_F53A,
    0x510E_527F, 0x9B05_688C, 0x1F83_D9AB, 0x5BE0_CD19,
  ]
  private static let permutation = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]
  private static let chunkStart: UInt32 = 1
  private static let chunkEnd: UInt32 = 2
  private static let root: UInt32 = 8
  private static let deriveKeyContext: UInt32 = 32
  private static let deriveKeyMaterial: UInt32 = 64

  /// `blake3::derive_key(context, material)` for `material` of at most 1024
  /// bytes (ours is 96).
  static func deriveKey(context: String, material: Data) -> Data {
    let contextKey = hash(Data(context.utf8), key: iv, flags: deriveKeyContext)
    let words = (0..<8).map { i in
      contextKey[(i * 4)..<(i * 4 + 4)].enumerated().reduce(UInt32(0)) {
        $0 | UInt32($1.element) << (8 * UInt32($1.offset))
      }
    }
    return hash(material, key: words, flags: deriveKeyMaterial)
  }

  /// The 32-byte root output of a single-chunk input.
  private static func hash(_ input: Data, key: [UInt32], flags: UInt32) -> Data {
    precondition(input.count <= 1024, "single chunk only")
    let bytes = [UInt8](input)
    let blocks = max(1, (bytes.count + 63) / 64)
    var cv = key
    for n in 0..<blocks {
      let start = n * 64
      let end = min(start + 64, bytes.count)
      var block = [UInt8](repeating: 0, count: 64)
      if start < end { block.replaceSubrange(0..<(end - start), with: bytes[start..<end]) }
      var blockFlags = flags
      if n == 0 { blockFlags |= chunkStart }
      if n == blocks - 1 { blockFlags |= chunkEnd | root }
      // Little-endian words, built in steps: as one expression it takes newer
      // Swift compilers too long to type-check.
      let words: [UInt32] = (0..<16).map { (i: Int) -> UInt32 in
        let b0 = UInt32(block[i * 4])
        let b1 = UInt32(block[i * 4 + 1]) << 8
        let b2 = UInt32(block[i * 4 + 2]) << 16
        let b3 = UInt32(block[i * 4 + 3]) << 24
        return b0 | b1 | b2 | b3
      }
      cv = Array(compress(cv, words, counter: 0, blockLength: UInt32(end - start), flags: blockFlags)[0..<8])
    }
    var out = Data()
    for w in cv { for s in stride(from: 0, to: 32, by: 8) { out.append(UInt8((w >> UInt32(s)) & 0xff)) } }
    return out
  }

  private static func compress(
    _ cv: [UInt32], _ block: [UInt32], counter: UInt64, blockLength: UInt32, flags: UInt32
  ) -> [UInt32] {
    var s: [UInt32] = cv + Array(iv[0..<4]) + [
      UInt32(truncatingIfNeeded: counter), UInt32(truncatingIfNeeded: counter >> 32), blockLength,
      flags,
    ]
    var m = block
    func g(_ a: Int, _ b: Int, _ c: Int, _ d: Int, _ x: UInt32, _ y: UInt32) {
      s[a] = s[a] &+ s[b] &+ x
      s[d] = (s[d] ^ s[a]).rotatedRight(16)
      s[c] = s[c] &+ s[d]
      s[b] = (s[b] ^ s[c]).rotatedRight(12)
      s[a] = s[a] &+ s[b] &+ y
      s[d] = (s[d] ^ s[a]).rotatedRight(8)
      s[c] = s[c] &+ s[d]
      s[b] = (s[b] ^ s[c]).rotatedRight(7)
    }
    for round in 0..<7 {
      g(0, 4, 8, 12, m[0], m[1])
      g(1, 5, 9, 13, m[2], m[3])
      g(2, 6, 10, 14, m[4], m[5])
      g(3, 7, 11, 15, m[6], m[7])
      g(0, 5, 10, 15, m[8], m[9])
      g(1, 6, 11, 12, m[10], m[11])
      g(2, 7, 8, 13, m[12], m[13])
      g(3, 4, 9, 14, m[14], m[15])
      if round < 6 { m = permutation.map { m[$0] } }
    }
    for i in 0..<8 {
      s[i] ^= s[i + 8]
      s[i + 8] ^= cv[i]
    }
    return s
  }
}

extension UInt32 {
  fileprivate func rotatedRight(_ n: UInt32) -> UInt32 { (self >> n) | (self << (32 - n)) }
}
