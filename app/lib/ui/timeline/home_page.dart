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

  /// Width of the conversation list beside a conversation.
  static const listWidth = 340.0;

  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> {
  bool _dropHover = false;
  bool _choosing = false;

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
      content = Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            width: HomePage.listWidth,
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
                  ),
          ),
        ],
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
