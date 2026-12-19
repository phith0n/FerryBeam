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

///
/// Decided by the (core-cleaned) file name only, never by the type the
/// sending device claimed ([mime] is ignored on purpose).
bool isImageFile(String name, String mime) =>
    _imageExtensions.contains(_extension(name));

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
    // The core's cleaned name of the file on disk, not the name the other
    // device declared (which may contain "/", ".." or direction controls).
    // It is what "Save as" suggests and what a dragged-out copy is called.
    name: fileNameOf(path),
    mime: item.mime,
    size: item.size,
  );
}

/// Last component of [path], for either separator.
String fileNameOf(String path) {
  final cut = path.lastIndexOf(RegExp(r'[\\/]'));
  return cut < 0 ? path : path.substring(cut + 1);
}

/// A file this device has bytes for: received, or sent from here (the
/// user's own original). Only received files go to the system viewers;
/// both can be shown in FerryBeam's own image viewer.
String? viewablePath(FileItem item) =>
    item.state == FileState.done || item.state == FileState.local
    ? item.localPath
    : null;
