import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/platform_services.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import 'conversation_list.dart';
import 'send_to.dart';
import 'timeline_page.dart';

/// The first page (docs/p2p-design.md 12.1).
///
/// * One other device (or none yet): the conversation with it, nothing to
///   choose.
/// * Two or more: the list of conversations ("All devices" first, then one
///   per device). On a phone a tap opens one in place of the list (back
///   returns); on a wide window the list is on the left and the chosen
///   conversation on the right.
///
/// Files dropped on the window go to the only other device, or to the
/// device the user picks ([sendFromOutside]).
class HomePage extends StatefulWidget {
  const HomePage({super.key, required this.onAddDevice, this.active = true});

  final VoidCallback onAddDevice;

  /// This is the page on screen (the system's back goes to the list only
  /// then).
  final bool active;

  /// Width of the conversation list beside a conversation, until the user
  /// drags the divider (the width is then kept, see
  /// `AppController.listWidth`).
  static const listWidth = 264.0;

  /// The list is never dragged narrower or wider than this, and always
  /// leaves [minConversationWidth] for the conversation.
  static const minListWidth = 200.0;
  static const maxListWidth = 440.0;
  static const minConversationWidth = 360.0;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  bool _dropHover = false;
  bool _choosing = false;

  /// The list's width while the divider is being dragged.
  double? _dragWidth;

  Future<void> _dropped(List<String> paths) async {
    if (paths.isEmpty) return;
    await sendFromOutside(
      context,
      share: SharedPayload(paths: paths),
      confirm: false,
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final platform = AppScope.platformOf(context);
    final others = app.others;

    Widget content;
    if (!app.listMode) {
      content = ConversationPage(
        scope: Scope.everything,
        onAddDevice: widget.onAddDevice,
      );
    } else if (context.isWide) {
      final open = app.openScope;
      if (open == null && !_choosing) {
        // Something is always open beside the list: "All devices" at first.
        _choosing = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          _choosing = false;
          if (mounted && app.listMode && app.openScope == null) {
            app.openConversation(Scope.allDevices);
          }
        });
      }
      content = LayoutBuilder(
        builder: (context, box) {
          // Whatever was chosen, the conversation keeps room of its own.
          final most = (box.maxWidth - HomePage.minConversationWidth).clamp(
            HomePage.minListWidth,
            HomePage.maxListWidth,
          );
          double fit(double w) => w.clamp(HomePage.minListWidth, most);
          final width = fit(_dragWidth ?? app.listWidth ?? HomePage.listWidth);
          return Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SizedBox(
                width: width,
                child: ConversationList(
                  onAddDevice: widget.onAddDevice,
                  showBanners: false,
                  selected: open,
                ),
              ),
              // The divider is the handle: drag to resize, double-click to
              // go back to the usual width.
              MouseRegion(
                cursor: SystemMouseCursors.resizeColumn,
                child: GestureDetector(
                  key: const ValueKey('list-resize-handle'),
                  behavior: HitTestBehavior.opaque,
                  onHorizontalDragStart: (_) =>
                      setState(() => _dragWidth = width),
                  onHorizontalDragUpdate: (d) => setState(
                    () => _dragWidth = fit((_dragWidth ?? width) + d.delta.dx),
                  ),
                  onHorizontalDragEnd: (_) {
                    final w = _dragWidth;
                    setState(() => _dragWidth = null);
                    if (w != null) app.setListWidth(w);
                  },
                  onDoubleTap: () => app.setListWidth(null),
                  child: SizedBox(
                    width: 9,
                    child: Center(
                      child: VerticalDivider(width: 1, color: c.line),
                    ),
                  ),
                ),
              ),
              Expanded(
                child: open == null
                    ? const SizedBox.shrink()
                    : ConversationPage(
                        key: ValueKey(open),
                        scope: open,
                        onAddDevice: widget.onAddDevice,
                      ),
              ),
            ],
          );
        },
      );
    } else if (app.openScope case final open?) {
      content = PopScope(
        canPop: !widget.active,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) app.closeConversation();
        },
        child: ConversationPage(
          key: ValueKey(open),
          scope: open,
          onAddDevice: widget.onAddDevice,
          showBack: true,
          showBanners: false,
        ),
      );
    } else {
      content = ConversationList(onAddDevice: widget.onAddDevice);
    }

    final hint = app.listMode
        ? l.dropToSendHintChoose
        : others.length == 1
        ? l.dropToSendHintTo(others.single.device.name)
        : l.noOtherDevice;
    return platform.dropTarget(
      onHover: (hovering) => setState(() => _dropHover = hovering),
      onDrop: _dropped,
      child: Stack(
        children: [
          Positioned.fill(child: content),
          if (_dropHover) Positioned.fill(child: DropOverlay(hint: hint)),
        ],
      ),
    );
  }
}
