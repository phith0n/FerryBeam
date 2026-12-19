// Checks EnvelopeOpener.swift and NotificationText.swift against the core's
// fixture. Not part of any target; run `check_opener.sh` on a Mac.
import Foundation

func fail(_ why: String) -> Never {
  print("FAIL: \(why)")
  exit(1)
}

func hex(_ s: String) -> Data { Data(hex: s)! }

let path = CommandLine.arguments[1]
let json = try! JSONSerialization.jsonObject(with: Data(contentsOf: URL(fileURLWithPath: path)))
  as! [String: Any]
let me = hex(json["recipient"] as! String)
let key = hex(json["open_key"] as! String)
let author = hex(json["author"] as! String)
let envelope = Data(base64Encoded: json["envelope"] as! String)!
let expect = json["expect"] as! [[String: Any]]

let items = try! EnvelopeOpener.open(envelope, me: me, openKey: key)
guard items.count == expect.count else { fail("\(items.count) items, expected \(expect.count)") }
for (item, want) in zip(items, expect) {
  guard item.author == author else { fail("author") }
  guard item.toAll == (want["to_all"] as! Bool) else { fail("to_all") }
  switch (item.kind, want["kind"] as! String) {
  case let (.text(text), "text"): guard text == want["text"] as! String else { fail("text") }
  case let (.file(name), "file"): guard name == want["name"] as! String else { fail("name") }
  case (.other, "retract"): break
  default: fail("kind \(item.kind)")
  }
}

// Every byte matters: a flipped bit anywhere is refused.
for i in [0, 1, 20, 33, 40, envelope.count - 1] {
  var bad = envelope
  bad[i] ^= 1
  if (try? EnvelopeOpener.open(bad, me: me, openKey: key)) != nil { fail("flip at \(i) accepted") }
}
var wrongKey = key
wrongKey[1] ^= 1  // not byte 0: X25519 clears its low three bits
if (try? EnvelopeOpener.open(envelope, me: me, openKey: wrongKey)) != nil { fail("wrong key") }
if (try? EnvelopeOpener.open(Data(), me: me, openKey: key)) != nil { fail("empty") }

// What the notification would say.
let names = [author.hexString: "MacBook"]
let one = NotificationText.make(items: [items[0]], from: author, names: names)
guard one?.title == "MacBook", one?.body == "你好，FerryBeam 👋\n第二行", one?.target == "everything"
else { fail("text notification \(String(describing: one))") }
let file = NotificationText.make(items: [items[1]], from: author, names: names)
guard file?.body == "照片.jpg" else { fail("file notification") }
let many = NotificationText.make(items: Array(items[0...1]), from: author, names: names)
guard many?.countOfItems == 2 else { fail("several items") }
guard NotificationText.make(items: [items[2]], from: author, names: names) == nil else {
  fail("a retraction alone is not shown")
}
guard NotificationText.make(items: [items[0]], from: author, names: [:]) == nil else {
  fail("an unknown author is not named")
}
let listNames = [author.hexString: "MacBook", String(repeating: "ab", count: 32): "Pixel"]
guard NotificationText.make(items: [items[0]], from: author, names: listNames)?.target
  == "with:\(author.hexString)"
else { fail("target in list mode") }
let long = NotificationText.make(
  items: [EnvelopeOpener.Item(author: author, toAll: true, kind: .text(String(repeating: "长", count: 500)))],
  from: author, names: listNames)
guard long?.body.count == NotificationText.maxBody + 1, long?.target == "all" else {
  fail("long text")
}
print("OK: \(items.count) messages opened, forged one dropped, tampering refused")
