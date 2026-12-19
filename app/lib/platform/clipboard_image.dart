import 'dart:io';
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

// ------------------------------------------------- pasting a picture

/// Computers: where a picture pasted from the clipboard is written before
/// it is sent, `<system temp>/ferrybeam-paste/<random>/<name>.png`, one
/// folder per picture. Sending hands the file over to the core
/// (`send_files_moving`); removing it from the send box deletes its folder;
/// what a closed or crashed app left behind is swept at the next start
/// (`Outbox`).
///
/// Linux: in the user's own runtime folder (`$XDG_RUNTIME_DIR`) when there
/// is one. `/tmp` is shared by every user of the computer, and a folder of
/// this name made by one of them could not be written by the others.
String pasteDirectory() {
  final runtime = Platform.isLinux
      ? Platform.environment['XDG_RUNTIME_DIR']
      : null;
  final base = runtime != null && runtime.isNotEmpty
      ? runtime
      : Directory.systemTemp.path;
  return '$base${Platform.pathSeparator}ferrybeam-paste';
}

/// The name of a pasted picture: `image-YYYYMMDD-HHMMSS.png`, local time.
String pastedPictureName(DateTime now) {
  String two(int n) => n.toString().padLeft(2, '0');
  return 'image-${now.year.toString().padLeft(4, '0')}${two(now.month)}'
      '${two(now.day)}-${two(now.hour)}${two(now.minute)}${two(now.second)}'
      '.png';
}

/// Writes [png] as a new pasted picture under [root] ([pasteDirectory]) and
/// answers its path.
Future<String> writePastedPicture(
  Uint8List png, {
  required String root,
  required DateTime now,
}) async {
  final parent = await Directory(root).create(recursive: true);
  // A new folder with a random name (owner-only on macOS and Linux).
  final folder = await parent.createTemp();
  final file = File(
    '${folder.path}${Platform.pathSeparator}${pastedPictureName(now)}',
  );
  await file.writeAsBytes(png, flush: true);
  return file.path;
}

/// The folder of a pasted picture at [path], directly inside [root]
/// (`<root>/<folder>/<file>`), or null when [path] is anything else.
/// Only such folders are ever deleted.
String? pasteFolderOf(String path, String root) {
  final prefix = root.endsWith(Platform.pathSeparator)
      ? root
      : '$root${Platform.pathSeparator}';
  if (!path.startsWith(prefix)) return null;
  final parts = path.substring(prefix.length).split(RegExp(r'[\\/]'));
  if (parts.length != 2) return null;
  for (final part in parts) {
    if (part.isEmpty || part == '.' || part == '..') return null;
  }
  return '$prefix${parts.first}';
}

/// What the clipboard's picture bytes become as a PNG file: PNG as it is
/// (macOS, Linux), a Windows bitmap (the clipboard plugin answers a `.bmp`
/// file's bytes there) converted by [pngFromBmp]. Null for anything else.
Uint8List? pngForPaste(Uint8List bytes) {
  if (isPng(bytes)) return bytes;
  return pngFromBmp(bytes);
}

const _pngSignature = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

/// [bytes] start like a PNG file.
bool isPng(Uint8List bytes) {
  if (bytes.length < _pngSignature.length) return false;
  for (var i = 0; i < _pngSignature.length; i++) {
    if (bytes[i] != _pngSignature[i]) return false;
  }
  return true;
}

/// An uncompressed 24- or 32-bit `.bmp` file (BITMAPFILEHEADER, then a
/// BITMAPINFOHEADER or a later version, `BI_RGB`, rows bottom-up or, with a
/// negative height, top-down) as an opaque RGB PNG. The fourth byte of a
/// 32-bit pixel is ignored: in a clipboard bitmap it is usually 0, not an
/// alpha value. Null when [bmp] is not such a file or is cut short.
Uint8List? pngFromBmp(Uint8List bmp) {
  const fileHeader = 14;
  if (bmp.length < fileHeader + 40 || bmp[0] != 0x42 || bmp[1] != 0x4D) {
    return null;
  }
  final data = ByteData.sublistView(bmp);
  final offset = data.getUint32(10, Endian.little);
  final infoSize = data.getUint32(14, Endian.little);
  final width = data.getInt32(18, Endian.little);
  final rawHeight = data.getInt32(22, Endian.little);
  final bitCount = data.getUint16(28, Endian.little);
  final compression = data.getUint32(30, Endian.little);
  if (infoSize < 40 ||
      width <= 0 ||
      rawHeight == 0 ||
      (bitCount != 24 && bitCount != 32) ||
      compression != 0) {
    return null;
  }
  final topDown = rawHeight < 0;
  final height = rawHeight.abs();
  final bytesPerPixel = bitCount ~/ 8;
  final stride = (width * bitCount + 31) ~/ 32 * 4;
  // Both are at most the file's length, so the product cannot overflow.
  if (stride > bmp.length || height > bmp.length) return null;
  if (offset < fileHeader + infoSize || offset + stride * height > bmp.length) {
    return null;
  }

  // PNG scanlines: a filter byte (0, none) and R G B per pixel.
  final rowOut = 1 + width * 3;
  final raw = Uint8List(rowOut * height);
  for (var y = 0; y < height; y++) {
    var from = offset + (topDown ? y : height - 1 - y) * stride;
    var to = y * rowOut + 1;
    for (var x = 0; x < width; x++, from += bytesPerPixel, to += 3) {
      raw[to] = bmp[from + 2];
      raw[to + 1] = bmp[from + 1];
      raw[to + 2] = bmp[from];
    }
  }

  final header = ByteData(13)
    ..setUint32(0, width)
    ..setUint32(4, height)
    ..setUint8(8, 8) // bit depth
    ..setUint8(9, 2) // colour type 2: RGB, no alpha
    ..setUint8(10, 0) // compression
    ..setUint8(11, 0) // filter method
    ..setUint8(12, 0); // no interlace
  final compressed = ZLibCodec().encode(raw);
  final out = BytesBuilder(copy: false)
    ..add(_pngSignature)
    ..add(_pngChunk('IHDR', header.buffer.asUint8List()))
    ..add(
      _pngChunk(
        'IDAT',
        compressed is Uint8List ? compressed : Uint8List.fromList(compressed),
      ),
    )
    ..add(_pngChunk('IEND', Uint8List(0)));
  return out.takeBytes();
}

Uint8List _pngChunk(String type, Uint8List body) {
  final out = Uint8List(12 + body.length);
  final view = ByteData.sublistView(out);
  view.setUint32(0, body.length);
  for (var i = 0; i < 4; i++) {
    out[4 + i] = type.codeUnitAt(i);
  }
  out.setAll(8, body);
  view.setUint32(8 + body.length, _crc32(out, 4, 8 + body.length));
  return out;
}

final _crcTable = List<int>.generate(256, (n) {
  var c = n;
  for (var k = 0; k < 8; k++) {
    c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
  }
  return c;
});

int _crc32(Uint8List bytes, int start, int end) {
  var c = 0xFFFFFFFF;
  for (var i = start; i < end; i++) {
    c = _crcTable[(c ^ bytes[i]) & 0xFF] ^ (c >> 8);
  }
  return c ^ 0xFFFFFFFF;
}
