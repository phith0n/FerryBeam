import 'dart:isolate';
import 'dart:typed_data';
import 'dart:ui' as ui;

/// A picture made ready for the system clipboard on macOS, iOS and
/// Windows (Android hands over the file instead).
class ClipboardImage {
  const ClipboardImage({required this.png, this.dib});

  /// PNG, which every one of these systems and the apps people paste into
  /// (chat apps, Word, Pages) take. Converting whatever the file is (JPEG,
  /// WebP, HEIC, GIF's first frame...) avoids handing over a format the
  /// receiving app may not read.
  final Uint8List png;

  /// Windows only: the same picture as a device-independent bitmap
  /// (`CF_DIB`), the format every Windows program understands. Older
  /// programs ignore transparency in it, so it is laid on white.
  final Uint8List? dib;
}

/// The longest side a copied picture keeps. Larger pictures are scaled
/// down: a 12-megapixel phone photo (4032 x 3024) passes unchanged, and the
/// raw pixels stay below 64 MB on their way to the clipboard.
const clipboardMaxSide = 4096;

/// Reads and decodes the picture at [path] and encodes it for the
/// clipboard. The caller has checked that it is safe to decode
/// (`safeToDecode`). Throws when the file cannot be read or decoded.
Future<ClipboardImage> encodeForClipboard(
  String path, {
  required bool windows,
}) async {
  final buffer = await ui.ImmutableBuffer.fromFilePath(path);
  final ui.ImageDescriptor descriptor;
  try {
    descriptor = await ui.ImageDescriptor.encoded(buffer);
  } finally {
    buffer.dispose();
  }
  final ui.Image image;
  try {
    final longSide = descriptor.width > descriptor.height
        ? descriptor.width
        : descriptor.height;
    final scale = longSide > clipboardMaxSide
        ? clipboardMaxSide / longSide
        : 1.0;
    final codec = await descriptor.instantiateCodec(
      targetWidth: (descriptor.width * scale).round(),
      targetHeight: (descriptor.height * scale).round(),
    );
    try {
      image = (await codec.getNextFrame()).image;
    } finally {
      codec.dispose();
    }
  } finally {
    descriptor.dispose();
  }
  try {
    final png = await image.toByteData(format: ui.ImageByteFormat.png);
    if (png == null) throw StateError('could not encode the picture');
    Uint8List? dib;
    if (windows) {
      final rgba = await image.toByteData(
        format: ui.ImageByteFormat.rawStraightRgba,
      );
      if (rgba == null) throw StateError('could not read the pixels');
      final width = image.width;
      final height = image.height;
      final pixels = rgba.buffer.asUint8List();
      dib = await Isolate.run(() => dibFromRgba(pixels, width, height));
    }
    return ClipboardImage(png: png.buffer.asUint8List(), dib: dib);
  } finally {
    image.dispose();
  }
}

/// A `CF_DIB` clipboard bitmap: a 40-byte BITMAPINFOHEADER followed by
/// 32-bit BGRX pixels, bottom row first. [rgba] is straight (not
/// premultiplied) RGBA, top row first; transparent parts become white.
Uint8List dibFromRgba(Uint8List rgba, int width, int height) {
  const header = 40;
  final out = Uint8List(header + width * height * 4);
  ByteData.sublistView(out, 0, header)
    ..setUint32(0, header, Endian.little) // biSize
    ..setInt32(4, width, Endian.little) // biWidth
    ..setInt32(8, height, Endian.little) // biHeight > 0: bottom-up
    ..setUint16(12, 1, Endian.little) // biPlanes
    ..setUint16(14, 32, Endian.little) // biBitCount
    ..setUint32(16, 0, Endian.little) // biCompression = BI_RGB
    ..setUint32(20, width * height * 4, Endian.little); // biSizeImage
  // The rest of the header (resolution, palette) stays zero.
  final rowBytes = width * 4;
  for (var y = 0; y < height; y++) {
    var from = y * rowBytes;
    var to = header + (height - 1 - y) * rowBytes;
    for (var x = 0; x < width; x++, from += 4, to += 4) {
      final a = rgba[from + 3];
      if (a == 255) {
        out[to] = rgba[from + 2];
        out[to + 1] = rgba[from + 1];
        out[to + 2] = rgba[from];
      } else {
        // Over white: c * a + 255 * (1 - a), in 0..255 integers.
        final white = 255 * (255 - a);
        out[to] = (rgba[from + 2] * a + white + 127) ~/ 255;
        out[to + 1] = (rgba[from + 1] * a + white + 127) ~/ 255;
        out[to + 2] = (rgba[from] * a + white + 127) ~/ 255;
      }
      out[to + 3] = 255;
    }
  }
  return out;
}
