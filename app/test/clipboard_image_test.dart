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

  group('a pasted picture', () {
    /// The picture's pixels as straight RGBA, top row first.
    Future<(int, int, List<int>)> decode(Uint8List png) async {
      final codec = await ui.instantiateImageCodec(png);
      final image = (await codec.getNextFrame()).image;
      final rgba = await image.toByteData(
        format: ui.ImageByteFormat.rawStraightRgba,
      );
      final result = (image.width, image.height, rgba!.buffer.asUint8List());
      image.dispose();
      codec.dispose();
      return result;
    }

    /// A `.bmp` file as the Windows clipboard plugin writes it: file header,
    /// 40-byte info header, BI_RGB, [rows] of pixel bytes as stored.
    Uint8List bmp({
      required int width,
      required int height,
      required int bitCount,
      required List<List<int>> rows,
    }) {
      final pixels = [for (final row in rows) ...row];
      final out = Uint8List(54 + pixels.length);
      ByteData.sublistView(out)
        ..setUint8(0, 0x42) // B
        ..setUint8(1, 0x4D) // M
        ..setUint32(2, out.length, Endian.little)
        ..setUint32(10, 54, Endian.little) // pixels start here
        ..setUint32(14, 40, Endian.little) // biSize
        ..setInt32(18, width, Endian.little)
        ..setInt32(22, height, Endian.little)
        ..setUint16(26, 1, Endian.little) // biPlanes
        ..setUint16(28, bitCount, Endian.little)
        ..setUint32(30, 0, Endian.little) // BI_RGB
        ..setUint32(34, pixels.length, Endian.little);
      out.setAll(54, pixels);
      return out;
    }

    test('a Windows bitmap becomes an opaque PNG, rows and colours in '
        'place', () async {
      // 2 x 2, bottom row first, B G R X with X = 0 as on the clipboard.
      // Top: red, green. Bottom: blue, a grey-blue (10, 20, 30).
      final file = bmp(
        width: 2,
        height: 2,
        bitCount: 32,
        rows: [
          [255, 0, 0, 0, 30, 20, 10, 0], // bottom
          [0, 0, 255, 0, 0, 255, 0, 0], // top
        ],
      );
      final png = pngForPaste(file)!;
      expect(isPng(png), isTrue);
      final (width, height, rgba) = await decode(png);
      expect([width, height], [2, 2]);
      expect(rgba, [
        255, 0, 0, 255, 0, 255, 0, 255, // top: red, green
        0, 0, 255, 255, 10, 20, 30, 255, // bottom: blue, grey-blue
      ]);
    });

    test('a top-down 24-bit bitmap with padded rows', () async {
      // 1 x 2: each row is 3 bytes of pixel and 1 of padding.
      final file = bmp(
        width: 1,
        height: -2,
        bitCount: 24,
        rows: [
          [0, 0, 255, 0], // top: red
          [255, 255, 255, 0], // bottom: white
        ],
      );
      final (width, height, rgba) = await decode(pngFromBmp(file)!);
      expect([width, height], [1, 2]);
      expect(rgba, [255, 0, 0, 255, 255, 255, 255, 255]);
    });

    test('PNG stays as it is; anything else is no picture', () {
      final dot = png(1, 1);
      expect(identical(pngForPaste(dot), dot), isTrue);
      expect(pngForPaste(Uint8List.fromList([1, 2, 3])), isNull);
      // Cut short: the header promises more rows than there are.
      final short = bmp(
        width: 2,
        height: 2,
        bitCount: 32,
        rows: [
          [0, 0, 0, 0, 0, 0, 0, 0],
        ],
      );
      expect(pngFromBmp(short), isNull);
      // Compressed or palette bitmaps are not what the clipboard gives.
      final palette = bmp(
        width: 1,
        height: 1,
        bitCount: 8,
        rows: [
          [0, 0, 0, 0],
        ],
      );
      expect(pngFromBmp(palette), isNull);
    });

    test('is written to its own folder, named by the local time', () async {
      final root =
          '${Directory.systemTemp.createTempSync('fb-paste').path}'
          '${Platform.pathSeparator}ferrybeam-paste';
      addTearDown(() => Directory(root).parent.deleteSync(recursive: true));
      final at = DateTime(2026, 3, 4, 5, 6, 7);
      expect(pastedPictureName(at), 'image-20260304-050607.png');

      final first = await writePastedPicture(png(1, 1), root: root, now: at);
      final second = await writePastedPicture(png(1, 1), root: root, now: at);
      expect(first, isNot(second));
      expect(fileNameOf(first), 'image-20260304-050607.png');
      expect(File(first).readAsBytesSync(), png(1, 1));
      final folder = pasteFolderOf(first, root);
      expect(folder, File(first).parent.path);
      expect(File(folder!).parent.path, root);
    });

    test('only a picture folder directly in the paste folder is ever '
        'deleted', () {
      final s = Platform.pathSeparator;
      final root = '${s}tmp${s}ferrybeam-paste';
      expect(pasteFolderOf('$root${s}abc${s}image.png', root), '$root${s}abc');
      expect(pasteFolderOf('$root${s}image.png', root), isNull);
      expect(pasteFolderOf('$root$s..${s}image.png', root), isNull);
      expect(pasteFolderOf('$root$s.${s}image.png', root), isNull);
      expect(pasteFolderOf('$root${s}a${s}b${s}image.png', root), isNull);
      expect(
        pasteFolderOf('${s}tmp${s}other${s}abc${s}image.png', root),
        isNull,
      );
      expect(pasteFolderOf('$root-x${s}abc${s}image.png', root), isNull);
    });
  });
}

String fileNameOf(String path) => path.split(RegExp(r'[\\/]')).last;
