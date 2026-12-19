import 'package:material_ui/material_ui.dart';

import '../../backend/models.dart';
import '../../theme/theme.dart';

IconData platformIconData(DevicePlatform platform) => switch (platform) {
  DevicePlatform.windows => Icons.desktop_windows_outlined,
  DevicePlatform.macos => Icons.laptop_mac_outlined,
  DevicePlatform.linux => Icons.computer_outlined,
  DevicePlatform.android => Icons.smartphone_outlined,
  DevicePlatform.ios => Icons.phone_iphone_outlined,
  DevicePlatform.cli => Icons.terminal_outlined,
  DevicePlatform.web => Icons.language_outlined,
};

class PlatformIcon extends StatelessWidget {
  const PlatformIcon(this.platform, {super.key, this.size = 16, this.color});

  final DevicePlatform platform;
  final double size;
  final Color? color;

  @override
  Widget build(BuildContext context) => Icon(
    platformIconData(platform),
    size: size,
    color: color ?? context.fb.inkSoft,
  );
}

IconData fileIconData(String mime, String name) {
  if (mime.startsWith('image/')) return Icons.image_outlined;
  if (mime.startsWith('video/')) return Icons.movie_outlined;
  if (mime.startsWith('audio/')) return Icons.graphic_eq_outlined;
  if (mime == 'application/pdf') return Icons.picture_as_pdf_outlined;
  if (mime.startsWith('text/')) return Icons.notes_outlined;
  final lower = name.toLowerCase();
  if (lower.endsWith('.zip') ||
      lower.endsWith('.zst') ||
      lower.endsWith('.gz') ||
      lower.endsWith('.7z') ||
      lower.endsWith('.rar')) {
    return Icons.folder_zip_outlined;
  }
  if (lower.endsWith('.xlsx') || lower.endsWith('.csv')) {
    return Icons.table_chart_outlined;
  }
  if (lower.endsWith('.apk')) return Icons.android_outlined;
  return Icons.insert_drive_file_outlined;
}
