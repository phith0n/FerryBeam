import 'dart:io';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

/// Pictures larger than this are not decoded inside FerryBeam (the system's
/// viewer gets them instead); see docs/development/app.md, "Received files:
/// preview, export and clipboard".
const maxDecodeBytes = 50 * 1024 * 1024;

/// Likewise for more pixels than this, whatever the file size: a small
/// file can claim huge dimensions and exhaust memory when decoded.
const maxDecodePixels = 100 * 1000 * 1000;

final _verdicts = <String, Future<bool>>{};

/// The verdicts that have arrived, readable without waiting.
final _settled = <String, bool>{};

/// Replaces the check in widget tests, whose made-up paths do not exist.
@visibleForTesting
Future<bool> Function(String path)? debugSafeToDecode;

/// Whether [path] is a picture FerryBeam may decode itself: within
/// [maxDecodeBytes], and its header (read without decoding any pixels)
/// declares at most [maxDecodePixels]. Remembered per path.
Future<bool> safeToDecode(String path) {
  final override = debugSafeToDecode;
  if (override != null) return override(path);
  return _verdicts.putIfAbsent(path, () async {
    final safe = await checkDecodable(path);
    _settled[path] = safe;
    return safe;
  });
}

/// [safeToDecode]'s answer if it has arrived already, else null. Lets a
/// picture that was checked before (its thumbnail was shown) be drawn in
/// the very first frame instead of after a frame of placeholder.
bool? knownSafeToDecode(String path) =>
    debugSafeToDecode == null ? _settled[path] : null;

/// The check itself, uncached.
@visibleForTesting
Future<bool> checkDecodable(String path) async {
  try {
    final file = File(path);
    if (await file.length() > maxDecodeBytes) return false;
    final buffer = await ui.ImmutableBuffer.fromFilePath(path);
    try {
      final descriptor = await ui.ImageDescriptor.encoded(buffer);
      final pixels = descriptor.width * descriptor.height;
      descriptor.dispose();
      return pixels > 0 && pixels <= maxDecodePixels;
    } finally {
      buffer.dispose();
    }
  } catch (_) {
    // Unreadable or not a format Flutter knows.
    return false;
  }
}

/// What a picture's card on the timeline decodes: about 1.5 times the
/// card's width in physical pixels. The viewer asks for the very same image
/// (same key in Flutter's image cache), so it can show it at once while
/// the full picture is decoded.
ImageProvider thumbnailImage(String path, double devicePixelRatio) =>
    ResizeImage.resizeIfNeeded(
      (thumbnailWidth * devicePixelRatio * 1.5).round(),
      null,
      FileImage(File(path)),
    );

/// The width of a picture's thumbnail on its card, in logical pixels.
const thumbnailWidth = 280.0;

/// [image] (a picture file) behind [safeToDecode]: shows [placeholder]
/// while checking, [fallback] when the picture is not safe to decode or
/// fails to.
class SafeImage extends StatelessWidget {
  const SafeImage({
    super.key,
    required this.path,
    required this.image,
    required this.fallback,
    this.placeholder,
    this.width,
    this.height,
    this.fit,
    this.semanticLabel,
    this.frameBuilder,
  });

  final String path;
  final ImageProvider image;
  final Widget fallback;

  /// While the check runs; [fallback] when null.
  final Widget? placeholder;
  final double? width;
  final double? height;
  final BoxFit? fit;
  final String? semanticLabel;
  final ImageFrameBuilder? frameBuilder;

  Widget _image() => Image(
    image: image,
    width: width,
    height: height,
    fit: fit,
    filterQuality: FilterQuality.medium,
    gaplessPlayback: true,
    semanticLabel: semanticLabel,
    frameBuilder: frameBuilder,
    errorBuilder: (context, error, _) => fallback,
  );

  @override
  Widget build(BuildContext context) {
    switch (knownSafeToDecode(path)) {
      case true:
        return _image();
      case false:
        return fallback;
      case null:
        return FutureBuilder<bool>(
          future: safeToDecode(path),
          builder: (context, snapshot) => switch (snapshot.data) {
            true => _image(),
            false => fallback,
            null => placeholder ?? fallback,
          },
        );
    }
  }
}
