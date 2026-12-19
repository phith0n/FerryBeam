import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

/// Writes a deterministic pseudo-random file: the same `(bytes, seed)` gives
/// the same content on every platform (xorshift32, little-endian words), so a
/// file generated on the phone by the test hooks can be checked against one
/// regenerated on the PC (`dart run tool/make_test_file.dart`).
///
/// Pure Dart (no Flutter imports) so the tool script can use it too.
Future<File> writeTestFile(String path, int bytes, {int seed = 1}) async {
  final file = File(path);
  await file.parent.create(recursive: true);
  final sink = file.openWrite();
  var x = seed == 0 ? 0x9E3779B9 : seed & 0xffffffff;
  const chunk = 1 << 20;
  final words = Uint32List(chunk ~/ 4);
  var left = bytes;
  while (left > 0) {
    for (var i = 0; i < words.length; i++) {
      x ^= (x << 13) & 0xffffffff;
      x ^= x >> 17;
      x ^= (x << 5) & 0xffffffff;
      words[i] = x;
    }
    final n = min(left, chunk);
    sink.add(Uint8List.fromList(words.buffer.asUint8List(0, n)));
    left -= n;
  }
  await sink.close();
  return file;
}
