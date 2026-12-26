import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../files/file_kind.dart';
import '../format.dart';
import '../scope.dart';
import '../widgets/action_menu.dart';
import '../widgets/platform_icon.dart';
import 'timeline_page.dart';

/// The main screen with two or more other devices, or with one while
/// devices that have left still have messages here: one row per
/// conversation, in the core's order. A tap opens the conversation; on a
/// wide window [selected] is the one open beside it. A long press or a
/// right-click offers to pin it or to delete its messages.
class ConversationList extends StatelessWidget {
  const ConversationList({
    super.key,
    required this.onAddDevice,
    this.showBanners = true,
    this.selected,
  });

  final VoidCallback onAddDevice;

  /// The notices about this device and its connection go under the
  /// header (on a wide window they are over the open conversation).
  final bool showBanners;
  final Scope? selected;

  @override
  Widget build(BuildContext context) {
    final app = AppScope.of(context);
    final rows = app.conversations;
    final c = context.fb;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const _ListHeader(),
        if (showBanners) HomeBanners(onAddDevice: onAddDevice),
        Expanded(
          child: ListView.separated(
            key: const PageStorageKey('conversations'),
            padding: const EdgeInsets.symmetric(vertical: 6),
            itemCount: rows.length,
            separatorBuilder: (context, i) => Divider(
              height: 1,
              indent: 72,
              color: c.line.withValues(alpha: 0.6),
            ),
            itemBuilder: (context, i) => _ConversationRow(
              conversation: rows[i],
              selected: rows[i].scope == selected,
            ),
          ),
        ),
      ],
    );
  }
}

/// "Messages" and how many devices are online.
class _ListHeader extends StatelessWidget {
  const _ListHeader();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final wide = context.isWide;
    final others = app.others;
    final online = others
        .where((m) => m.connection != PeerConnection.offline)
        .length;
    final status = online == 0
        ? l.timelineAllOffline
        : l.timelineOnline(online);
    return Container(
      key: const ValueKey('home-header'),
      decoration: BoxDecoration(
        color: c.fog,
        border: Border(bottom: BorderSide(color: c.line)),
      ),
      child: SafeArea(
        bottom: false,
        child: Padding(
          padding: EdgeInsets.fromLTRB(
            wide ? 20 : 16,
            wide ? 12 : 8,
            wide ? 20 : 16,
            wide ? 12 : 8,
          ),
          child: Column(
            crossAxisAlignment: wide
                ? CrossAxisAlignment.start
                : CrossAxisAlignment.center,
            children: [
              Text(
                l.navMessages,
                style: wide
                    ? context.text.titleLarge
                    : context.text.titleMedium,
              ),
              const SizedBox(height: 2),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Container(
                    width: 7,
                    height: 7,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: online > 0 ? c.direct : c.offline,
                    ),
                  ),
                  const SizedBox(width: 6),
                  Flexible(
                    child: Text(
                      status,
                      key: const ValueKey('home-status'),
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.bodySmall,
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _ConversationRow extends StatelessWidget {
  const _ConversationRow({required this.conversation, required this.selected});

  final Conversation conversation;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final c = context.fb;
    final app = AppScope.of(context);
    final scope = conversation.scope;
    final all = scope.isAllDevices;
    final member = all ? null : app.circle?.member(scope.deviceId!);
    final left = !all && member == null;
    final name = all
        ? l.allDevices
        : (member?.device.name ??
              (conversation.name.isEmpty
                  ? (app.nameOf(scope.deviceId!) ?? l.removedDevice)
                  : conversation.name));
    final last = conversation.last;
    final unread = app.unread[scope] ?? 0;
    final locale = Localizations.localeOf(context).toLanguageTag();
    final faded = left ? c.inkFaint : null;

    final icon = Stack(
      clipBehavior: Clip.none,
      children: [
        Container(
          width: 40,
          height: 40,
          decoration: BoxDecoration(
            color: selected ? c.fog : c.raised,
            borderRadius: BorderRadius.circular(FbShape.control),
          ),
          child: Icon(
            all
                ? Icons.devices_rounded
                : switch (member?.device.platform ?? conversation.platform) {
                    final p? => platformIconData(p),
                    null => Icons.devices_other_rounded,
                  },
            size: 20,
            color: left ? c.inkFaint : c.inkSoft,
          ),
        ),
        if (member != null)
          Positioned(
            right: -2,
            bottom: -2,
            child: Container(
              width: 11,
              height: 11,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: c.route(member.connection),
                border: Border.all(color: c.paper, width: 2),
              ),
            ),
          ),
      ],
    );

    final summary = _summary(context, last, all: all);
    final actions = _actions(context, name, left: left);
    return Material(
      color: selected ? c.paper : Colors.transparent,
      child: InkWell(
        key: ValueKey(
          all ? 'conversation-all' : 'conversation-${scope.deviceId}',
        ),
        onTap: () => app.openConversation(scope),
        // On a computer the menu is the right-click's alone.
        onLongPress: actions.isEmpty || AppScope.platformOf(context).isDesktop
            ? null
            : () => _menu(context, globalRectOf(context), actions),
        onSecondaryTapUp: actions.isEmpty
            ? null
            : (details) =>
                  _menu(context, details.globalPosition & Size.zero, actions),
        mouseCursor: fbClickCursor,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
          child: Row(
            children: [
              icon,
              const SizedBox(width: 16),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    // The name gives way; the time keeps its natural
                    // width, up to half the row (a date from another year
                    // on a narrow list). A device that left is greyed (and
                    // last); screen readers also hear "Removed".
                    LayoutBuilder(
                      builder: (context, box) => Row(
                        children: [
                          Expanded(
                            child: Text(
                              name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              semanticsLabel: left
                                  ? '$name, ${l.conversationRemoved}'
                                  : null,
                              style: context.text.titleSmall!.copyWith(
                                fontSize: 15,
                                color: faded,
                                fontWeight: unread > 0 ? FontWeight.w700 : null,
                              ),
                            ),
                          ),
                          if (last != null) ...[
                            const SizedBox(width: 8),
                            ConstrainedBox(
                              constraints: BoxConstraints(
                                maxWidth: box.maxWidth / 2,
                              ),
                              child: Text(
                                formatListTime(
                                  l,
                                  last.timestamp,
                                  DateTime.now(),
                                  locale,
                                ),
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: context.text.labelSmall!.copyWith(
                                  color: c.inkFaint,
                                  fontFeatures: const [
                                    FontFeature.tabularFigures(),
                                  ],
                                ),
                              ),
                            ),
                          ],
                        ],
                      ),
                    ),
                    const SizedBox(height: 3),
                    Row(
                      children: [
                        Expanded(
                          child: DefaultTextStyle.merge(
                            style: context.text.bodySmall!.copyWith(
                              color: left ? c.inkFaint : c.inkSoft,
                            ),
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            child: summary,
                          ),
                        ),
                        if (conversation.pinned) ...[
                          const SizedBox(width: 8),
                          Icon(
                            Icons.push_pin_rounded,
                            key: ValueKey('pinned-${scope.key}'),
                            size: 14,
                            color: c.inkFaint,
                            semanticLabel: l.conversationPinned,
                          ),
                        ],
                        if (unread > 0) ...[
                          const SizedBox(width: 8),
                          Semantics(
                            label: l.unreadCount(unread),
                            child: Container(
                              key: ValueKey('unread-${scope.key}'),
                              constraints: const BoxConstraints(minWidth: 20),
                              padding: const EdgeInsets.symmetric(
                                horizontal: 6,
                                vertical: 2,
                              ),
                              decoration: BoxDecoration(
                                color: c.ink,
                                borderRadius: BorderRadius.circular(10),
                              ),
                              child: Text(
                                unread > 99 ? '99+' : '$unread',
                                textAlign: TextAlign.center,
                                style: context.text.labelSmall!.copyWith(
                                  color: c.paper,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                          ),
                        ],
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  /// What the row's menu offers. A device that has left cannot be pinned.
  List<MenuAction> _actions(
    BuildContext context,
    String name, {
    required bool left,
  }) {
    final l = L10n.of(context);
    final pinned = conversation.pinned;
    return [
      if (!left)
        MenuAction(
          id: 'pin',
          icon: Icons.push_pin_outlined,
          label: pinned ? l.conversationUnpin : l.conversationPin,
          run: () => _setPinned(context, !pinned),
        ),
      if (conversation.last != null)
        MenuAction(
          id: 'deleteConversation',
          icon: Icons.delete_outline_rounded,
          label: l.deleteConversation,
          color: context.fb.danger,
          destructive: true,
          run: () =>
              confirmDeleteConversation(context, conversation.scope, name),
        ),
    ];
  }

  void _menu(BuildContext context, Rect anchor, List<MenuAction> actions) =>
      unawaited(showActionMenu(context, anchor: anchor, actions: actions));

  Future<void> _setPinned(BuildContext context, bool pinned) async {
    final l = L10n.of(context);
    final messenger = ScaffoldMessenger.of(context);
    try {
      await AppScope.read(context)
          .setPinned(conversation.scope, pinned: pinned);
    } on BackendException catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorText(l, e.code))));
    }
  }

  /// The newest message in one line: its text, or a file's name (a
  /// picture says so); in "All devices" a message from another device
  /// starts with that device's name.
  Widget _summary(
    BuildContext context,
    TimelineItem? last, {
    required bool all,
  }) {
    final l = L10n.of(context);
    if (last == null) {
      return Text(all ? l.allDevicesHint : l.conversationNoMessages);
    }
    final fromOther = all && !last.isMine && last.authorName.isNotEmpty;
    final file = switch (last) {
      TextItem() => null,
      final FileItem f => f,
    };
    if (file == null) {
      final firstLine = (last as TextItem).text.trim().split('\n').first;
      return Text(
        fromOther ? l.summaryFrom(last.authorName, firstLine) : firstLine,
      );
    }
    final picture = isImageFile(file.name, file.mime);
    final text = picture ? l.summaryPicture : file.displayName;
    final icon = picture
        ? Icons.image_outlined
        : fileIconData(file.mime, file.name);
    final from = fromOther ? l.summaryFrom(last.authorName, '') : '';
    return Row(
      children: [
        if (from.isNotEmpty)
          Flexible(
            child: Text(from, maxLines: 1, overflow: TextOverflow.ellipsis),
          ),
        Icon(icon, size: 14, color: context.fb.inkFaint),
        const SizedBox(width: 4),
        Flexible(
          child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis),
        ),
      ],
    );
  }
}
