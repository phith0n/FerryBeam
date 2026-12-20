import 'dart:io';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/photo_log.dart';
import '../../platform/platform_services.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../settings/connection_settings.dart' show ChoiceRow;
import '../widgets/adaptive.dart';
import '../widgets/route_glyph.dart' show routeLabel;

/// Sends what reached FerryBeam without a conversation: a share from
/// another app, or files dropped on the window.
///
/// With one other device it goes there; a share is still shown first
/// ([confirm]: another app started this, so nothing leaves until the user
/// has seen it and said yes). With more devices the user picks one of them
/// or "All devices", starting on the one used last. Answers whether it was
/// sent.
///
/// Photos shared on a phone ([appCopies]: they are copies in the outbox) are
/// converted like photos picked with "+" (`PlatformServices.preparePhotos`),
/// unless "Send photos as originals" is on; the dialog shows that switch.
Future<bool> sendFromOutside(
  BuildContext context, {
  SharedPayload share = const SharedPayload(),
  bool appCopies = false,
  required bool confirm,
}) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  final platform = AppScope.platformOf(context);
  final photos =
      appCopies && platform.canPreparePhotos && share.paths.any(_isPhoto);
  // This version must be updated first: said before anything is asked.
  // (AppController.sendFiles and sendText refuse in any case.)
  if (app.updates?.sendingBlocked ?? false) {
    messenger.showSnackBar(SnackBar(content: Text(l.updateRequiredNotice)));
    return false;
  }
  final others = app.others;
  if (others.isEmpty) {
    messenger.showSnackBar(SnackBar(content: Text(l.noOtherDevice)));
    return false;
  }
  Scope? target;
  if (others.length == 1 && !confirm) {
    target = Scope.withDevice(others.single.device.id);
  } else {
    target = await showFbDialog<Scope>(
      context: context,
      barrierDismissible: false,
      builder: (context) => TargetDialog(share: share, photos: photos),
    );
  }
  if (target == null) return false;
  final to = app.targetFor(target);
  if (to == null) return false;
  final text = share.text?.trim();
  try {
    if (share.paths.isNotEmpty) {
      // A converted photo replaces its copy in the same outbox folder.
      final originals = app.uiPrefs.photosAsOriginals;
      final paths = photos
          ? await preparePhotosForSending(
              platform,
              share.paths,
              convert: !originals,
              originals: originals,
            )
          : share.paths;
      await app.sendFiles(paths, to, appCopies: appCopies, from: target);
    }
    if (text != null && text.isNotEmpty) {
      await app.sendText(text, to, from: target);
    }
  } on BackendException catch (e) {
    if (context.mounted) showErrorSnackBar(context, e.code, e.message);
    return false;
  }
  messenger.showSnackBar(
    SnackBar(
      content: Text(
        share.paths.isEmpty ? l.sentText : l.sentFiles(share.paths.length),
      ),
    ),
  );
  return true;
}

/// A file that preparing may convert (JPEG, HEIC / HEIF, PNG), going by its
/// name: the switch is only worth showing for these. What is converted is
/// decided from the content.
bool _isPhoto(String path) {
  final name = path.toLowerCase();
  return name.endsWith('.jpg') ||
      name.endsWith('.jpeg') ||
      name.endsWith('.heic') ||
      name.endsWith('.heif') ||
      name.endsWith('.png');
}

/// Asks where something goes. One other device: "Send to Pixel 8?" with
/// what is being sent. More: a single choice of "All devices" or one of
/// them, starting on the last one used. Pops the chosen [Scope], or null.
class TargetDialog extends StatefulWidget {
  const TargetDialog({super.key, required this.share, this.photos = false});

  /// What is being sent, shown above the choice (a shared text, shortened;
  /// each file with its size).
  final SharedPayload share;

  /// Photos are among the files and this device can convert them: the
  /// dialog offers "Send photos as originals", the remembered choice of the
  /// "+" menu.
  final bool photos;

  @override
  State<TargetDialog> createState() => _TargetDialogState();
}

class _TargetDialogState extends State<TargetDialog> {
  Scope? _chosen;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final others = app.others;
    final one = others.length == 1;
    final last = app.lastTarget;
    final valid =
        last != null &&
        (last.isAllDevices || app.deviceOf(last.deviceId ?? '') != null);
    final chosen =
        _chosen ??
        (one
            ? Scope.withDevice(others.single.device.id)
            : (valid ? last : Scope.allDevices));

    Widget choice(Scope scope, String title, {String? body, Member? member}) =>
        ChoiceRow(
          key: ValueKey(
            scope.isAllDevices ? 'target-all' : 'target-${scope.deviceId}',
          ),
          title: title,
          body: body,
          route: member?.connection,
          selected: chosen == scope,
          enabled: true,
          onTap: () => setState(() => _chosen = scope),
        );

    return FbAlertDialog(
      key: const ValueKey('target-dialog'),
      title: Text(one ? l.targetOne(others.single.device.name) : l.targetTitle),
      content: SizedBox(
        width: 400,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SharePreview(
                share: widget.share,
                // Photos are converted after Send: the size shown is the
                // original's, unless they are sent as originals.
                photosAsOriginalSizes:
                    widget.photos && !app.uiPrefs.photosAsOriginals,
              ),
              if (widget.photos) _originalsRow(context),
              if (!one) ...[
                if (!widget.share.isEmpty) const SizedBox(height: 8),
                choice(
                  Scope.allDevices,
                  l.allDevices,
                  body: l.targetAllBody(others.length),
                ),
                for (final m in others)
                  choice(
                    Scope.withDevice(m.device.id),
                    m.device.name,
                    body: routeLabel(l, m.connection),
                    member: m,
                  ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        FbDialogAction(
          label: l.cancel,
          onPressed: () => Navigator.of(context).pop(),
        ),
        FbDialogAction(
          key: const ValueKey('target-send'),
          label: l.send,
          primary: true,
          onPressed: () => Navigator.of(context).pop(chosen),
        ),
      ],
    );
  }

  /// The switch rebuilds the whole dialog, so the sizes above follow it.
  Widget _originalsRow(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.read(context);
    final on = app.uiPrefs.photosAsOriginals;
    void set(bool value) => setState(
      () => app.setUiPrefs(app.uiPrefs.copyWith(photosAsOriginals: value)),
    );
    return InkWell(
      key: const ValueKey('photos-as-originals-row'),
      onTap: () => set(!on),
      child: Padding(
        padding: const EdgeInsets.only(top: 12),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    l.photosAsOriginals,
                    style: context.text.titleSmall!.copyWith(fontSize: 15),
                  ),
                  const SizedBox(height: 4),
                  Text(l.photosAsOriginalsHint, style: context.text.bodySmall),
                ],
              ),
            ),
            const SizedBox(width: 12),
            FbSwitch(
              key: const ValueKey('photos-as-originals'),
              value: on,
              onChanged: set,
            ),
          ],
        ),
      ),
    );
  }
}

/// A shared text (shortened) and each file with its size.
class SharePreview extends StatelessWidget {
  const SharePreview({
    super.key,
    required this.share,
    this.photosAsOriginalSizes = false,
  });

  final SharedPayload share;

  /// Photos will be converted after Send, so their size is shown as the
  /// original's ("Original 3.0 MB"); the converted size is not known yet.
  /// Other files show their size as it is.
  final bool photosAsOriginalSizes;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final text = share.text?.trim();
    String size(String path) {
      final bytes = formatBytes(_sizeOf(path));
      return photosAsOriginalSizes && _isPhoto(path)
          ? l.originalSize(bytes)
          : bytes;
    }

    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (text != null && text.isNotEmpty)
          Text(
            text.length > 300 ? '${text.substring(0, 300)}…' : text,
            maxLines: 6,
            overflow: TextOverflow.ellipsis,
          ),
        for (final path in share.paths)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              '${path.split(RegExp(r'[\\/]')).last}  ·  ${size(path)}',
            ),
          ),
      ],
    );
  }

  static int _sizeOf(String path) {
    try {
      return File(path).lengthSync();
    } on FileSystemException {
      return 0;
    }
  }
}
