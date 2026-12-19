import 'dart:io';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

/// Pictures larger than this are not decoded inside FerryBeam (the system's
/// viewer gets them instead); see docs/design.md 14.8.
const maxDecodeBytes = 50 * 1024 * 1024;

/// Likewise for more pixels than this, whatever the file size: a small
/// file can claim huge dimensions and exhaust memory when decoded.
const maxDecodePixels = 100 * 1000 * 1000;

final _verdicts = <String, Future<bool>>{};

/// Replaces the check in widget tests, whose made-up paths do not exist.
@visibleForTesting
Future<bool> Function(String path)? debugSafeToDecode;

/// Whether [path] is a picture FerryBeam may decode itself: within
/// [maxDecodeBytes], and its header (read without decoding any pixels)
/// declares at most [maxDecodePixels]. Remembered per path.
Future<bool> safeToDecode(String path) {
  final override = debugSafeToDecode;
  if (override != null) return override(path);
  return _verdicts.putIfAbsent(path, () => checkDecodable(path));
}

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

/// [Image.file] behind [safeToDecode]: shows [fallback] while checking and
/// when the picture is not safe to decode or fails to.
class SafeImage extends StatelessWidget {
  const SafeImage({
    super.key,
    required this.path,
    required this.fallback,
    this.width,
    this.height,
    this.fit,
    this.cacheWidth,
    this.semanticLabel,
  });

  final String path;
  final Widget fallback;
  final double? width;
  final double? height;
  final BoxFit? fit;
  final int? cacheWidth;
  final String? semanticLabel;

  @override
  Widget build(BuildContext context) {
    return FutureBuilder<bool>(
      future: safeToDecode(path),
      builder: (context, snapshot) {
        if (snapshot.data != true) return fallback;
        return Image.file(
          File(path),
          width: width,
          height: height,
          fit: fit,
          cacheWidth: cacheWidth,
          filterQuality: FilterQuality.medium,
          gaplessPlayback: true,
          semanticLabel: semanticLabel,
          errorBuilder: (context, error, _) => fallback,
        );
      },
    );
  }
}
