import 'dart:io';
import 'dart:typed_data';

import 'package:ferrybeam/ui/files/safe_image.dart';
import 'package:flutter_test/flutter_test.dart';

/// PNG bytes: signature, IHDR with [width] x [height] (8-bit RGBA), and for
/// [complete] one IDAT and IEND. The CRCs are real, so decoders accept the
/// header.
Uint8List png(int width, int height, {bool complete = true}) {
  final out = BytesBuilder();
  out.add([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]);
  void chunk(String type, List<int> data) {
    final length = ByteData(4)..setUint32(0, data.length);
    out.add(length.buffer.asUint8List());
    final body = [...type.codeUnits, ...data];
    out.add(body);
    final crc = ByteData(4)..setUint32(0, _crc32(body));
    out.add(crc.buffer.asUint8List());
  }

  final ihdr = ByteData(13)
    ..setUint32(0, width)
    ..setUint32(4, height)
    ..setUint8(8, 8)
    ..setUint8(9, 6);
  chunk('IHDR', ihdr.buffer.asUint8List());
  if (complete) {
    // One transparent pixel, zlib-compressed (filter byte + 4 zero bytes).
    chunk('IDAT', [
      0x78,
      0x9C,
      0x63,
      0x60,
      0x00,
      0x02,
      0x00,
      0x00,
      0x05,
      0x00,
      0x01,
    ]);
    chunk('IEND', []);
  }
  return out.toBytes();
}

int _crc32(List<int> bytes) {
  var crc = 0xFFFFFFFF;
  for (final b in bytes) {
    crc ^= b;
    for (var k = 0; k < 8; k++) {
      crc = (crc & 1) != 0 ? (crc >> 1) ^ 0xEDB88320 : crc >> 1;
    }
  }
  return crc ^ 0xFFFFFFFF;
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  late Directory dir;

  setUp(() => dir = Directory.systemTemp.createTempSync('fb-safe-image'));
  tearDown(() => dir.deleteSync(recursive: true));

  test('a small ordinary picture may be decoded', () async {
    final file = File('${dir.path}/one.png')..writeAsBytesSync(png(1, 1));
    expect(await checkDecodable(file.path), isTrue);
  });

  test('a small file claiming 400 megapixels is refused', () async {
    final file = File('${dir.path}/bomb.png')
      ..writeAsBytesSync(png(20000, 20000));
    expect(file.lengthSync(), lessThan(100));
    expect(await checkDecodable(file.path), isFalse);
  });

  test('the limit is on pixels: 81 megapixels are still fine', () async {
    // Only the header is read, so the (tiny) pixel data does not matter.
    final file = File('${dir.path}/large.png')
      ..writeAsBytesSync(png(9000, 9000));
    expect(await checkDecodable(file.path), isTrue);
  });

  test('a file over 50 MB is refused without reading it', () async {
    final file = File('${dir.path}/big.png');
    final raf = file.openSync(mode: FileMode.write)
      ..writeFromSync(png(1, 1))
      ..truncateSync(maxDecodeBytes + 1);
    raf.closeSync();
    expect(await checkDecodable(file.path), isFalse);
  });

  test('not a picture, or missing, is refused', () async {
    final text = File('${dir.path}/note.png')..writeAsStringSync('hello');
    expect(await checkDecodable(text.path), isFalse);
    expect(await checkDecodable('${dir.path}/missing.png'), isFalse);
  });

  test('a verdict, once known, is readable without waiting', () async {
    final file = File('${dir.path}/known.png')..writeAsBytesSync(png(1, 1));
    expect(knownSafeToDecode(file.path), isNull);
    expect(await safeToDecode(file.path), isTrue);
    // What lets the viewer draw an already checked picture in its first
    // frame.
    expect(knownSafeToDecode(file.path), isTrue);
  });
}
