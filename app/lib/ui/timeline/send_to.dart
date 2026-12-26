import 'dart:io';

import 'package:flutter/rendering.dart' show RenderAbstractViewport;
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/photo_log.dart';
import '../../platform/platform_services.dart';
import '../../state/app_controller.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/adaptive.dart';
import '../widgets/route_glyph.dart' show RouteGlyph, routeLabel;

/// Sends what reached FerryBeam without a conversation: a share from
/// another app, or files dropped on the window.
///
/// With one other device it goes there; a share is still shown first
/// ([confirm]: another app started this, so nothing leaves until the user
/// has seen it and said yes). With more devices the user picks one of them
/// or "All devices", starting on the one used last. Both are asked in a
/// [TargetSheet]; closing it without Send is Cancel. Answers whether it was
/// sent.
///
/// Photos shared on a phone ([appCopies]: they are copies in the outbox) are
/// converted like photos picked with "+" (`PlatformServices.preparePhotos`),
/// unless "Send photos as originals" is on; the sheet shows that switch.
Future<bool> sendFromOutside(
  BuildContext context, {
  SharedPayload share = const SharedPayload(),
  bool appCopies = false,
  required bool confirm,
}) => _askAndSend(
  context,
  parts: [SharedPayload(text: share.text?.trim(), paths: share.paths)],
  appCopies: appCopies,
  confirm: confirm,
);

/// Forwards messages that are already here: asks once where they go, then
/// sends [parts] one after the other, each as a message of its own (or, with
/// several files, as pictures sent together). Texts go on exactly as they
/// are. The first failure stops it.
///
/// [candidates]: the only devices offered, by id (the ones that have none of
/// the messages). "All devices" then means these. [onConfirmed]: called once
/// the user has pressed Send, before anything is sent.
Future<void> forwardMessages(
  BuildContext context, {
  required List<SharedPayload> parts,
  required List<String> candidates,
  VoidCallback? onConfirmed,
}) => _askAndSend(
  context,
  parts: parts,
  confirm: true,
  candidates: candidates,
  onConfirmed: onConfirmed,
);

Future<bool> _askAndSend(
  BuildContext context, {
  required List<SharedPayload> parts,
  bool appCopies = false,
  required bool confirm,
  List<String>? candidates,
  VoidCallback? onConfirmed,
}) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  // For an error at the end: a forward's own context is a message row or the
  // selection bar, which may be gone by then.
  final root = Navigator.of(context, rootNavigator: true).context;
  final platform = AppScope.platformOf(context);
  final files = [for (final part in parts) ...part.paths];
  final photos = appCopies && platform.canPreparePhotos && files.any(_isPhoto);
  final to = await _askTarget(
    context,
    parts: parts,
    photos: photos,
    confirm: confirm,
    candidates: candidates,
  );
  if (to == null) return false;
  onConfirmed?.call();
  try {
    for (final part in parts) {
      if (part.paths.isNotEmpty) {
        // A converted photo replaces its copy in the same outbox folder.
        final originals = app.uiPrefs.photosAsOriginals;
        final paths = photos
            ? await preparePhotosForSending(
                platform,
                part.paths,
                convert: !originals,
                originals: originals,
              )
            : part.paths;
        await app.sendFiles(paths, to, appCopies: appCopies);
      }
      final text = part.text;
      if (text != null && text.isNotEmpty) await app.sendText(text, to);
    }
  } on BackendException catch (e) {
    if (root.mounted) showErrorSnackBar(root, e.code, e.message);
    return false;
  }
  final mixed = parts.length > 1 && parts.any((part) => part.paths.isEmpty);
  messenger.showSnackBar(
    SnackBar(
      content: Text(
        files.isEmpty
            ? l.sentText
            : mixed
            ? l.sentMessages(_messageCount(parts))
            : l.sentFiles(files.length),
      ),
    ),
  );
  return true;
}

/// Where [parts] go: asked in a [TargetSheet], or the only other device
/// without asking (not [confirm]). Null when the user said no, or nothing can
/// be sent now, which is said.
Future<SendTo?> _askTarget(
  BuildContext context, {
  required List<SharedPayload> parts,
  required bool photos,
  required bool confirm,
  List<String>? candidates,
}) async {
  final l = L10n.of(context);
  final app = AppScope.read(context);
  final messenger = ScaffoldMessenger.of(context);
  // This version must be updated first: said before anything is asked.
  // (AppController.sendFiles and sendText refuse in any case.)
  if (app.updates?.sendingBlocked ?? false) {
    messenger.showSnackBar(SnackBar(content: Text(l.updateRequiredNotice)));
    return null;
  }
  final others = _offered(app, candidates);
  if (others.isEmpty) {
    messenger.showSnackBar(SnackBar(content: Text(l.noOtherDevice)));
    return null;
  }
  Scope? target;
  if (others.length == 1 && !confirm) {
    target = Scope.withDevice(others.single.device.id);
  } else if (AppScope.platformOf(context).isDesktop) {
    target = await showFbDialog<Scope>(
      context: context,
      builder: (context) => Dialog(
        clipBehavior: Clip.antiAlias,
        // As wide as the "Add device" dialog.
        constraints: const BoxConstraints(maxWidth: 480),
        child: TargetSheet(
          parts: parts,
          photos: photos,
          candidates: candidates,
          dialog: true,
        ),
      ),
    );
  } else {
    target = await showModalBottomSheet<Scope>(
      context: context,
      useRootNavigator: true,
      useSafeArea: true,
      showDragHandle: true,
      // As tall as what it shows, up to the cap in [TargetSheet].
      isScrollControlled: true,
      // Not edge to edge on a tablet or a wide window.
      constraints: const BoxConstraints(maxWidth: 560),
      // Quick, like the share sheets people know; closing is quicker still.
      sheetAnimationStyle: const AnimationStyle(
        duration: Duration(milliseconds: 200),
        reverseDuration: Duration(milliseconds: 150),
      ),
      builder: (context) =>
          TargetSheet(parts: parts, photos: photos, candidates: candidates),
    );
  }
  if (target == null) return null;
  final to = app.targetFor(target);
  if (to == null) return null;
  if (to.isAll && candidates != null) {
    // Read again: the devices may have changed while the sheet was open.
    final offered = _offered(app, candidates);
    if (offered.isEmpty) return null;
    if (offered.length < app.others.length) {
      return SendTo.devices([for (final m in offered) m.device.id]);
    }
  }
  return to;
}

/// How many messages [parts] make: each text and each file is one.
int _messageCount(List<SharedPayload> parts) => parts.fold(
  0,
  (sum, part) => sum + part.paths.length + (part.text == null ? 0 : 1),
);

/// The other devices that can be chosen: all, or the [candidates] still
/// among them.
List<Member> _offered(AppController app, List<String>? candidates) => [
  for (final m in app.others)
    if (candidates == null || candidates.contains(m.device.id)) m,
];

/// A file that preparing may convert, going by its name: the switch is only
/// worth showing for these. What is converted is decided from the content.
bool _isPhoto(String path) {
  final name = path.toLowerCase();
  return name.endsWith('.jpg') ||
      name.endsWith('.jpeg') ||
      name.endsWith('.heic') ||
      name.endsWith('.heif') ||
      name.endsWith('.png');
}

/// Asks where something goes, in a bottom sheet, or on a computer in a
/// dialog in the middle of the window ([dialog]). One other device: "Send to
/// Pixel 8?" with what is being sent. More: a single choice of "All devices"
/// or one of them, starting on the last one used. Pops the chosen [Scope]
/// on Send, or null.
///
/// The title, what is being sent and the buttons stay in place; only the
/// list of devices scrolls, so many devices or many files never push the
/// choice or the buttons off the screen. On a short screen (a phone held
/// sideways, or very large text) the title and what is being sent scroll
/// with the list; only the buttons stay.
class TargetSheet extends StatefulWidget {
  const TargetSheet({
    super.key,
    required this.parts,
    this.photos = false,
    this.candidates,
    this.dialog = false,
  });

  /// What is being sent, summed up above the choice: a shared text
  /// (shortened), one file with its size, or how many files and their
  /// total size. Several messages forwarded together: how many, and their
  /// files.
  final List<SharedPayload> parts;

  /// Photos are among the files and this device can convert them: the
  /// sheet offers "Send photos as originals", the remembered choice of the
  /// "+" menu.
  final bool photos;

  /// The only devices offered, by id; null for every other device.
  final List<String>? candidates;

  /// Laid out like the app's other dialogs: their margins, and the buttons
  /// at the bottom right.
  final bool dialog;

  /// The sheet, drag handle included, is at most this share of the screen's
  /// height.
  static const maxHeightFactor = 0.9;

  /// Below this screen height (divided by the text size the user chose, as
  /// large text makes the title and summary taller), a fixed title and
  /// summary would leave the list a row or two, or no room at all.
  static const shortScreen = 520.0;

  @override
  State<TargetSheet> createState() => _TargetSheetState();
}

class _TargetSheetState extends State<TargetSheet> {
  Scope? _chosen;

  /// The row selected when the sheet opened, scrolled into view then.
  Scope? _initial;
  final _initialRow = GlobalKey();

  late final List<int> _sizes = [
    for (final part in widget.parts)
      for (final path in part.paths) _sizeOf(path),
  ];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _revealInitial());
  }

  /// The row chosen at the start may be far down a long list: brought to
  /// the middle of the visible part, unless it is already in view.
  void _revealInitial() {
    final row = _initialRow.currentContext;
    if (!mounted || row == null) return;
    final box = row.findRenderObject();
    final scrollable = Scrollable.maybeOf(row);
    if (box == null || scrollable == null) return;
    final viewport = RenderAbstractViewport.maybeOf(box);
    if (viewport == null) return;
    final pixels = scrollable.position.pixels;
    final atTop = viewport.getOffsetToReveal(box, 0).offset;
    final atBottom = viewport.getOffsetToReveal(box, 1).offset;
    if (pixels <= atTop && pixels >= atBottom) return;
    Scrollable.ensureVisible(row, alignment: 0.5);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final others = _offered(app, widget.candidates);
    final one = others.length == 1;
    final last = app.lastTarget;
    final valid =
        last != null &&
        (last.isAllDevices || others.any((m) => m.device.id == last.deviceId));
    final chosen =
        _chosen ??
        (one
            ? Scope.withDevice(others.single.device.id)
            : (valid ? last : Scope.allDevices));
    _initial ??= chosen;
    final dialog = widget.dialog;
    final margin = dialog ? 24.0 : 20.0;

    Widget choice(Scope scope, String title, Widget trailing) {
      final row = _TargetRow(
        key: ValueKey(
          scope.isAllDevices ? 'target-all' : 'target-${scope.deviceId}',
        ),
        title: title,
        trailing: trailing,
        selected: chosen == scope,
        margin: margin,
        onTap: () => setState(() => _chosen = scope),
      );
      return scope == _initial
          ? KeyedSubtree(key: _initialRow, child: row)
          : row;
    }

    final header = Padding(
      padding: EdgeInsets.fromLTRB(margin, dialog ? 24 : 0, margin, 16),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            one ? l.targetOne(others.single.device.name) : l.targetTitle,
            style: context.text.titleLarge,
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
          ),
          if (widget.parts.any((part) => !part.isEmpty)) ...[
            const SizedBox(height: 12),
            _ShareSummary(
              parts: widget.parts,
              sizes: _sizes,
              // Photos are converted only after Send.
              photosAsOriginalSizes:
                  widget.photos && !app.uiPrefs.photosAsOriginals,
            ),
          ],
          if (widget.photos) _originalsRow(context),
        ],
      ),
    );

    void cancel() => Navigator.of(context).pop();
    final sendButton = FilledButton(
      key: const ValueKey('target-send'),
      onPressed: () => Navigator.of(context).pop(chosen),
      child: Text(l.send),
    );
    final footer = SafeArea(
      top: false,
      child: Padding(
        padding: dialog
            ? const EdgeInsets.fromLTRB(24, 16, 24, 24)
            : const EdgeInsets.fromLTRB(20, 12, 20, 16),
        child: dialog
            ? OverflowBar(
                alignment: MainAxisAlignment.end,
                overflowAlignment: OverflowBarAlignment.end,
                spacing: 8,
                children: [
                  TextButton(
                    key: const ValueKey('target-cancel'),
                    onPressed: cancel,
                    child: Text(l.cancel),
                  ),
                  sendButton,
                ],
              )
            : Row(
                children: [
                  OutlinedButton(
                    key: const ValueKey('target-cancel'),
                    onPressed: cancel,
                    child: Text(l.cancel),
                  ),
                  const SizedBox(width: 12),
                  Expanded(child: sendButton),
                ],
              ),
      ),
    );

    // The conversation list's rows, as far as they are on offer.
    final offered = {for (final m in others) m.device.id: m};
    final rows = [
      for (final Conversation(:scope) in app.conversations)
        if (scope.isAllDevices)
          choice(
            scope,
            l.allDevices,
            Text(
              l.targetDeviceCount(others.length),
              style: context.text.bodySmall,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          )
        else if (offered[scope.deviceId] case final m?)
          choice(scope, m.device.name, _RouteStatus(m.connection)),
    ];
    // Lines above and below the list: a row cut off at either one says
    // there is more.
    const line = Divider(height: 1);
    Widget scrolling(List<Widget> children) => Flexible(
      child: SingleChildScrollView(
        key: const ValueKey('target-list'),
        padding: const EdgeInsets.only(bottom: 4),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: children,
        ),
      ),
    );

    return ConstrainedBox(
      key: const ValueKey('target-sheet'),
      constraints: BoxConstraints(
        // A sheet's drag handle sits above this content.
        maxHeight:
            MediaQuery.sizeOf(context).height * TargetSheet.maxHeightFactor -
            (dialog ? 0 : kMinInteractiveDimension),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (_short(context)) ...[
            scrolling([
              header,
              if (!one) ...[line, const SizedBox(height: 4), ...rows],
            ]),
            line,
          ] else ...[
            header,
            if (!one) ...[
              line,
              scrolling([const SizedBox(height: 4), ...rows]),
              line,
            ],
          ],
          footer,
        ],
      ),
    );
  }

  /// The screen is short for this sheet: its height, counted in text of
  /// normal size (large text makes the title and summary taller), is below
  /// [TargetSheet.shortScreen].
  static bool _short(BuildContext context) {
    final height = MediaQuery.sizeOf(context).height;
    final scale = MediaQuery.textScalerOf(context).scale(100) / 100;
    return height / scale < TargetSheet.shortScreen;
  }

  /// Rebuilds the whole sheet, so the sizes above follow the switch.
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

  static int _sizeOf(String path) {
    try {
      return File(path).lengthSync();
    } on FileSystemException {
      return 0;
    }
  }
}

/// One choice of the sheet on one line: a radio dot (on iPhone a checkmark
/// on the chosen row, as in `ChoiceRow`), the name, and at the end what it
/// says about the choice (the connection, or how many devices).
/// The end never takes more than a bounded share of the row, so a long
/// status in any language leaves the name room.
class _TargetRow extends StatelessWidget {
  const _TargetRow({
    super.key,
    required this.title,
    required this.trailing,
    required this.selected,
    required this.margin,
    required this.onTap,
  });

  final String title;
  final Widget trailing;
  final bool selected;

  /// Left and right of the row's content.
  final double margin;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.fb;
    return MergeSemantics(
      child: Semantics(
        inMutuallyExclusiveGroup: true,
        checked: selected,
        child: InkWell(
          onTap: onTap,
          mouseCursor: fbClickCursor,
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: 48),
            child: Padding(
              padding: EdgeInsets.symmetric(horizontal: margin, vertical: 10),
              child: LayoutBuilder(
                builder: (context, box) => Row(
                  children: [
                    if (useCupertino(context))
                      SizedBox(
                        width: 20,
                        height: 20,
                        child: selected
                            ? OverflowBox(
                                maxWidth: 22,
                                maxHeight: 22,
                                child: Icon(
                                  Icons.check_rounded,
                                  key: const ValueKey('target-check'),
                                  size: 22,
                                  color: c.ink,
                                ),
                              )
                            : null,
                      )
                    else
                      Container(
                        key: const ValueKey('target-dot'),
                        width: 20,
                        height: 20,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          border: Border.all(
                            color: selected ? c.ink : c.inkFaint,
                            width: selected ? 6 : 1.5,
                          ),
                        ),
                      ),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Text(
                        title,
                        style: context.text.titleSmall!.copyWith(fontSize: 15),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    const SizedBox(width: 12),
                    ConstrainedBox(
                      constraints: BoxConstraints(
                        maxWidth: box.maxWidth * 0.45,
                      ),
                      child: trailing,
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The connection as its glyph and word, in its colour; the word is cut
/// short when the row has no room for it.
class _RouteStatus extends StatelessWidget {
  const _RouteStatus(this.connection);

  final PeerConnection connection;

  @override
  Widget build(BuildContext context) {
    final color = context.fb.route(connection);
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        RouteGlyph(connection, width: 24),
        const SizedBox(width: 6),
        Flexible(
          child: Text(
            routeLabel(L10n.of(context), connection),
            style: context.text.labelMedium!.copyWith(color: color),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ],
    );
  }
}

/// What is being sent, in a few lines at most: a shared text (up to three
/// lines), one file with its size, or how many files and their total size.
/// For several messages: how many, and all their files as one line.
class _ShareSummary extends StatelessWidget {
  const _ShareSummary({
    required this.parts,
    required this.sizes,
    this.photosAsOriginalSizes = false,
  });

  final List<SharedPayload> parts;

  /// The size of each of the files in [parts], in the same order.
  final List<int> sizes;

  /// Photos will be converted: a size that includes a photo is the
  /// original's ("Original 3.0 MB").
  final bool photosAsOriginalSizes;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final several = parts.length > 1;
    final text = several
        ? l.targetMessages(_messageCount(parts))
        : parts.single.text?.trim();
    final paths = [for (final part in parts) ...part.paths];
    final soft = context.text.bodyMedium!.copyWith(color: c.inkSoft);
    // [bytes] of [files]: the original's size when a photo among them will
    // be converted.
    String size(List<String> files, int bytes) =>
        photosAsOriginalSizes && files.any(_isPhoto)
        ? l.originalSize(formatBytes(bytes))
        : formatBytes(bytes);
    Widget fileLine(IconData icon, Widget label) => Row(
      children: [
        Icon(icon, size: 18, color: c.inkSoft),
        const SizedBox(width: 8),
        Expanded(child: label),
      ],
    );
    return Container(
      key: const ValueKey('target-summary'),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
      decoration: BoxDecoration(
        color: c.fog,
        borderRadius: BorderRadius.circular(FbShape.control),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (text != null && text.isNotEmpty)
            Text(
              text.length > 300 ? '${text.substring(0, 300)}…' : text,
              maxLines: 3,
              overflow: TextOverflow.ellipsis,
            ),
          if (text != null && text.isNotEmpty && paths.isNotEmpty)
            const SizedBox(height: 8),
          if (paths.length == 1 && !several)
            fileLine(
              Icons.insert_drive_file_outlined,
              // The name gives way; the size stays.
              Row(
                children: [
                  Flexible(
                    child: Text(
                      paths.single.split(RegExp(r'[\\/]')).last,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  Text('  ·  ${size(paths, sizes.single)}', style: soft),
                ],
              ),
            )
          else if (paths.isNotEmpty)
            fileLine(
              Icons.file_copy_outlined,
              Text(
                l.targetFiles(
                  paths.length,
                  size(paths, sizes.fold(0, (sum, bytes) => sum + bytes)),
                ),
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
        ],
      ),
    );
  }
}
