import '../../backend/backend.dart';
import '../../platform/platform_services.dart';

String _extension(String name) {
  final dot = name.lastIndexOf('.');
  return dot < 0 ? '' : name.substring(dot + 1).toLowerCase();
}

/// Formats Flutter's own decoders handle (plus HEIC/HEIF and AVIF, which
/// the system decoders on Apple platforms and recent Android usually
/// handle; when they do not, the thumbnail falls back to the icon and a tap
/// opens the system's viewer). No third-party decoders.
const _imageExtensions = {
  'jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'wbmp', 'heic', 'heif', //
  'avif',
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

/// Kinds of file that Windows would *run* (or hand to a script host or
/// installer) rather than show when opened with the default program.
/// FerryBeam never opens these with one click; the user can find them in
/// their folder or save them, and decide from there.
///
/// The same list as `kPrograms` in `windows/runner/file_safety.cpp`, which
/// also asks the system (`AssocIsDangerous`); this copy lets the UI warn
/// without a round trip. It is a fallback for types the system does not
/// flag (measured on Windows 11: msix, appx, appinstaller, jar, py, sh,
/// rdp, themepack, diagcab, xll, search-ms, ...).
const _programExtensions = {
  // Programs and installers.
  'exe', 'com', 'scr', 'pif', 'cpl', 'msi', 'msp', 'mst', 'msix', //
  'msixbundle', 'appx', 'appxbundle', 'appinstaller', 'application', //
  'appref-ms', 'xbap', 'vsto', 'gadget', 'jar', 'jnlp', //
  // Scripts (cmd, PowerShell, Windows Script Host, mshta, Python, Git Bash).
  'bat', 'cmd', 'ps1', 'psm1', 'psd1', 'ps1xml', 'psc1', 'pssc', 'vb', //
  'vbs', 'vbe', 'js', 'jse', 'ws', 'wsf', 'wsc', 'wsh', 'sct', 'hta', 'py', //
  'pyw', 'pyz', 'pyzw', 'pyc', 'sh', //
  // Shortcuts and shell files that point somewhere else or run something.
  'lnk', 'url', 'website', 'scf', 'shs', 'shb', 'settingcontent-ms', //
  'library-ms', 'search-ms', 'searchconnector-ms', 'rdp', 'wsb', //
  // Change the system when opened.
  'reg', 'inf', 'ins', 'isp', 'msc', 'theme', 'themepack', //
  'deskthemepack', 'diagcab', 'diagcfg', 'diagpkg', //
  // Help files and add-ins that can run code.
  'chm', 'hlp', 'xll', 'ade', 'adp', 'mde', //
  // Disk images: opening one mounts it.
  'iso', 'img', 'vhd', 'vhdx', //
};

bool isProgramFile(String name) =>
    _programExtensions.contains(_extension(name));

/// The finished file of [item] in FerryBeam's own storage, or null if there
/// is none (not received, or removed from this device).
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

/// The file of [item] that a tap opens in the system's viewer: a received
/// file, or one sent from this device. On a phone that is the copy
/// FerryBeam keeps; on a computer it is the user's own file where they
/// keep it ([LocalFile.own]). Null when this device has no bytes for it.
LocalFile? openableFile(FileItem item) {
  final received = receivedFile(item);
  if (received != null) return received;
  final path = item.localPath;
  if (item.state != FileState.local || path == null) return null;
  return LocalFile(
    path: path,
    name: fileNameOf(path),
    mime: item.mime,
    size: item.size,
    own: !item.internal,
  );
}

/// Last component of [path], for either separator.
String fileNameOf(String path) {
  final cut = path.lastIndexOf(RegExp(r'[\\/]'));
  return cut < 0 ? path : path.substring(cut + 1);
}

/// A file this device has bytes for: received, or sent from here (the
/// user's own original). A picture among them is shown in FerryBeam's own
/// image viewer; [openableFile] is what goes to the system's viewer.
String? viewablePath(FileItem item) =>
    item.state == FileState.done || item.state == FileState.local
    ? item.localPath
    : null;
