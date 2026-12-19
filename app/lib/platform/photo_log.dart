import 'dart:io';

import 'app_log.dart';
import 'platform_services.dart';

/// Prepares picked or shared photos for sending ([convert]: through
/// [PlatformServices.preparePhotos]; otherwise as they are) and logs one
/// line per photo: its format and size as picked, and how it was sent.
/// [originals]: the user's "send photos as originals" switch.
///
/// The lines answer "why did this photo arrive as a JPEG?" afterwards;
/// like every [AppLog] line they carry no file names, only the extension.
Future<List<String>> preparePhotosForSending(
  PlatformServices platform,
  List<String> paths, {
  required bool convert,
  required bool originals,
}) async {
  final picked = [for (final p in paths) _describe(p)];
  final sent = convert ? await platform.preparePhotos(paths) : paths;
  for (var i = 0; i < paths.length; i++) {
    final now = convert ? _describe(sent[i]) : picked[i];
    final how = originals
        ? 'sent as original'
        : now == picked[i]
        ? 'sent unchanged'
        : 'sent as $now';
    AppLog.info('photo picked: ${picked[i]}, $how');
  }
  return sent;
}

/// `jpeg 1217 KB`: the extension and the size, or `?` where unknown.
String _describe(String path) {
  final name = path.split(RegExp(r'[/\\]')).last;
  final dot = name.lastIndexOf('.');
  final ext = dot > 0 ? name.substring(dot + 1).toLowerCase() : '?';
  int? bytes;
  try {
    bytes = File(path).lengthSync();
  } on FileSystemException {
    bytes = null;
  }
  return '$ext ${bytes == null ? '?' : '${(bytes + 1023) ~/ 1024} KB'}';
}
