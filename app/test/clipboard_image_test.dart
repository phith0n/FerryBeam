import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:ferrybeam/platform/clipboard_image.dart';
import 'package:flutter_test/flutter_test.dart';

import 'safe_image_test.dart' show png;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('the Windows bitmap is bottom-up BGR on white', () {
    // 1 x 2: an opaque red pixel above a half-transparent blue one.
    final rgba = Uint8List.fromList([255, 0, 0, 255, 0, 0, 255, 128]);
    final dib = dibFromRgba(rgba, 1, 2);
    final header = ByteData.sublistView(dib, 0, 40);
    expect(dib.length, 40 + 2 * 4);
    expect(header.getUint32(0, Endian.little), 40);
    expect(header.getInt32(4, Endian.little), 1);
    expect(header.getInt32(8, Endian.little), 2);
    expect(header.getUint16(12, Endian.little), 1);
    expect(header.getUint16(14, Endian.little), 32);
    expect(header.getUint32(16, Endian.little), 0);
    expect(header.getUint32(20, Endian.little), 8);
    // First stored row is the bottom one: blue half over white.
    expect(dib.sublist(40, 44), [255, 127, 127, 255]);
    // Then the top one: red, as B G R X.
    expect(dib.sublist(44, 48), [0, 0, 255, 255]);
  });

  test('a picture file becomes PNG (and a bitmap on Windows)', () async {
    final dir = Directory.systemTemp.createTempSync('fb-clipboard');
    addTearDown(() => dir.deleteSync(recursive: true));
    final file = File('${dir.path}/dot.png')..writeAsBytesSync(png(1, 1));

    final image = await encodeForClipboard(file.path, windows: true);
    final codec = await ui.instantiateImageCodec(image.png);
    final frame = await codec.getNextFrame();
    expect([frame.image.width, frame.image.height], [1, 1]);
    frame.image.dispose();
    codec.dispose();
    // The one pixel is fully transparent: white in the bitmap.
    expect(image.dib!.sublist(40), [255, 255, 255, 255]);

    final elsewhere = await encodeForClipboard(file.path, windows: false);
    expect(elsewhere.dib, isNull);
  });
}
