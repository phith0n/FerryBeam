import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../platform/platform_services.dart';
import '../../theme/theme.dart';
import '../scope.dart';
import 'conversation_list.dart';
import 'send_to.dart';
import 'timeline_page.dart';

/// The first page (docs/development/app.md, "UI principles").
///
/// * One other device (or none yet): the conversation with it, nothing to
///   choose.
/// * Two or more: the list of conversations ("All devices" and one per
///   device). On a phone a tap pushes the conversation over the list
///   (back, or a swipe from the left edge on iOS, returns); on a wide window
///   the list is on the left and the chosen conversation on the right.
///
/// Files dropped on the window are staged in the send box of the
/// conversation on screen ([Composer.stageDropped]) and wait for Send.
/// With no conversation on screen that can send (a narrow window showing
/// only the list), they go to the only other device, or to the device the
/// user picks ([sendFromOutside]).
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

  /// How far the divider's handle reaches to each side of its line.
  static const _handleReach = 4.0;

  /// Phones: the list and, pushed over it, the open conversation.
  final _phoneNavigator = GlobalKey<NavigatorState>();

  Future<void> _dropped(List<String> paths) async {
    if (paths.isEmpty) return;
    final shown = AppScope.read(context).shownScope;
    if (shown != null && Composer.stageDropped(shown, paths)) return;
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
        active: widget.active,
      );
    } else if (context.isWide) {
      final open = app.openScope;
      if (open == null && !_choosing) {
        // Something is always open beside the list: its first row.
        _choosing = true;
        WidgetsBinding.instance.addPostFrameCallback((_) {
          _choosing = false;
          final first = app.conversations.firstOrNull;
          if (mounted &&
              app.listMode &&
              app.openScope == null &&
              first != null) {
            app.openConversation(first.scope);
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
          return Stack(
            children: [
              Positioned.fill(
                child: Row(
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
                    VerticalDivider(width: 1, color: c.line),
                    Expanded(
                      child: open == null
                          ? const SizedBox.shrink()
                          : ConversationPage(
                              key: ValueKey(open),
                              scope: open,
                              onAddDevice: widget.onAddDevice,
                              active: widget.active,
                            ),
                    ),
                  ],
                ),
              ),
              // The divider is the handle: drag to resize, double-click to
              // go back to the usual width. It is wider than the line and
              // lies over the edges of both sides, so they reach the line.
              Positioned(
                left: width - _handleReach,
                top: 0,
                bottom: 0,
                width: 1 + 2 * _handleReach,
                child: MouseRegion(
                  cursor: SystemMouseCursors.resizeColumn,
                  child: GestureDetector(
                    key: const ValueKey('list-resize-handle'),
                    behavior: HitTestBehavior.opaque,
                    onHorizontalDragStart: (_) =>
                        setState(() => _dragWidth = width),
                    onHorizontalDragUpdate: (d) => setState(
                      () =>
                          _dragWidth = fit((_dragWidth ?? width) + d.delta.dx),
                    ),
                    onHorizontalDragEnd: (_) {
                      final w = _dragWidth;
                      setState(() => _dragWidth = null);
                      if (w != null) app.setListWidth(w);
                    },
                    onDoubleTap: () => app.setListWidth(null),
                  ),
                ),
              ),
            ],
          );
        },
      );
    } else {
      // Phone: the list, and the open conversation as a page pushed over it
      // (its own navigator, so the tab bar stays). Being a real route gives
      // the platform's back: swipe from the left edge on iOS, the system
      // back (and its predictive animation) on Android.
      final open = app.openScope;
      final background = Theme.of(context).scaffoldBackgroundColor;
      content = NavigatorPopHandler(
        enabled: widget.active && open != null,
        // The page itself may keep a back to end selecting messages first;
        // otherwise it is popped, and [onDidRemovePage] closes it.
        onPopWithResult: (_) => _phoneNavigator.currentState?.maybePop(),
        child: Navigator(
          key: _phoneNavigator,
          pages: [
            MaterialPage<void>(
              key: const ValueKey('conversation-list'),
              child: ConversationList(onAddDevice: widget.onAddDevice),
            ),
            if (open != null)
              MaterialPage<void>(
                key: ValueKey(('conversation', open)),
                arguments: open,
                child: ColoredBox(
                  color: background,
                  child: ConversationPage(
                    key: ValueKey(open),
                    scope: open,
                    onAddDevice: widget.onAddDevice,
                    showBack: true,
                    showBanners: false,
                    active: widget.active,
                  ),
                ),
              ),
          ],
          // A swipe back (or any pop) has finished: the conversation is
          // closed. Replacing one conversation with another also removes a
          // page, so only the one still open counts.
          onDidRemovePage: (page) {
            final open = app.openScope;
            if (open != null && page.arguments == open) {
              app.closeConversation();
            }
          },
        ),
      );
    }

    // Over a conversation that can send, a drop is staged in its send box.
    // Otherwise it is sent: with one other device straight to it, else to
    // the device picked after the drop.
    final shown = app.shownScope;
    final staging = shown != null && Composer.takesDrops(shown)
        ? app.targetFor(shown)
        : null;
    final String title;
    final String hint;
    if (staging != null) {
      title = l.dropToAdd;
      hint = staging.isAll
          ? l.dropToSendHintAll
          : l.dropToSendHintTo(app.nameOf(staging.devices!.single) ?? '');
    } else if (app.updates?.sendingBlocked ?? false) {
      // Nothing can be sent until FerryBeam is updated; a drop says so.
      title = l.dropToSend;
      hint = l.updateRequiredNotice;
    } else {
      title = l.dropToSend;
      hint = others.length == 1
          ? l.dropToSendHintNow(others.single.device.name)
          : app.listMode
          ? l.dropToSendHintChoose
          : l.noOtherDevice;
    }
    return platform.dropTarget(
      onHover: (hovering) => setState(() => _dropHover = hovering),
      onDrop: _dropped,
      child: Stack(
        children: [
          Positioned.fill(child: content),
          if (_dropHover)
            Positioned.fill(
              child: DropOverlay(title: title, hint: hint),
            ),
        ],
      ),
    );
  }
}
