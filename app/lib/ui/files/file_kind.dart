import '../../backend/backend.dart';
import '../../platform/platform_services.dart';

String _extension(String name) {
  final dot = name.lastIndexOf('.');
  return dot < 0 ? '' : name.substring(dot + 1).toLowerCase();
}

/// Formats Flutter's own decoders handle (plus HEIC/HEIF, which the system
/// decoders on Apple platforms and recent Android usually handle; when they
/// do not, the thumbnail falls back to the icon and the viewer offers the
/// system's viewer). No third-party decoders.
const _imageExtensions = {
  'jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'wbmp', 'heic', 'heif', //
};

bool isImageFile(String name, String mime) {
  final ext = _extension(name);
  if (_imageExtensions.contains(ext)) return true;
  return mime.startsWith('image/') &&
      !mime.contains('svg') &&
      !mime.contains('tiff') &&
      ext.isEmpty;
}

bool isVideoFile(String name, String mime) =>
    mime.startsWith('video/') ||
    const {
      'mp4',
      'mov',
      'm4v',
      '3gp',
      'webm',
      'mkv',
      'avi',
    }.contains(_extension(name));

/// Larger pictures get no thumbnail (decoding them in the list would cost
/// too much memory); they still open in the viewer.
const thumbnailMaxBytes = 60 * 1024 * 1024;

/// Kinds of file that Windows would *run* rather than show when opened with
/// the default program. FerryBeam never opens these with one click; the
/// user can save them and decide from there.
const _programExtensions = {
  'exe',
  'msi',
  'msix',
  'msixbundle',
  'appx',
  'appxbundle',
  'bat',
  'cmd',
  'com',
  'scr',
  'pif',
  'cpl',
  'msc',
  'ps1',
  'psm1',
  'vbs',
  'vbe',
  'js',
  'jse',
  'wsf',
  'wsh',
  'hta',
  'lnk',
  'url',
  'reg',
  'inf',
  'jar',
  'appref-ms',
  'application',
  'gadget',
  'scf',
  'settingcontent-ms',
  'library-ms',
  'search-ms',
  'chm',
  'diagcab',
  'xll',
  'iso',
  'img',
  'vhd',
  'vhdx',
};

bool isProgramFile(String name) =>
    _programExtensions.contains(_extension(name));

/// The finished file of [item] in FerryBeam's own storage, or null if there
/// is none (not received, removed from this device, or a file an older
/// version saved to the Downloads folder).
LocalFile? receivedFile(FileItem item) {
  final path = item.localPath;
  if (item.state != FileState.done || !item.internal || path == null) {
    return null;
  }
  return LocalFile(
    path: path,
    name: item.name,
    mime: item.mime,
    size: item.size,
  );
}

/// A file this device has bytes for: received, or sent from here (the
/// user's own original). Only received files go to the system viewers;
/// both can be shown in FerryBeam's own image viewer.
String? viewablePath(FileItem item) =>
    item.state == FileState.done || item.state == FileState.local
    ? item.localPath
    : null;
