import 'package:flutter/widgets.dart';

import '../../backend/backend.dart';

/// The messages picked in one conversation, to delete or forward them
/// together. Started with "Select" in a message's "…" menu, ended by Cancel,
/// by "back", or as soon as the user has confirmed deleting or forwarding
/// them; how that goes no longer concerns it.
///
/// What is picked are the rows of the timeline: a message, or a grid of
/// pictures as a whole. It holds ids only: a message that is deleted
/// meanwhile is no longer among the rows and so no longer counts.
class MessageSelection extends ChangeNotifier {
  final Set<ItemId> _ids = {};
  bool _active = false;

  /// Messages are being picked: rows toggle, nothing in them reacts, and
  /// the selection bar takes the place of the send box.
  bool get active => _active;

  /// The row showing [items] is picked. One picture is enough for a grid,
  /// so pictures that join a picked grid later are part of what is shown as
  /// picked.
  bool contains(List<TimelineItem> items) =>
      items.any((item) => _ids.contains(item.id));

  /// Starts picking, with the row showing [items] picked.
  void start(List<TimelineItem> items) {
    _active = true;
    _ids
      ..clear()
      ..addAll([for (final item in items) item.id]);
    notifyListeners();
  }

  /// Picks the row showing [items], or takes it out again.
  void toggle(List<TimelineItem> items) {
    final ids = [for (final item in items) item.id];
    contains(items) ? _ids.removeAll(ids) : _ids.addAll(ids);
    notifyListeners();
  }

  void end() {
    if (!_active) return;
    _active = false;
    _ids.clear();
    notifyListeners();
  }
}

/// Hands a conversation's [MessageSelection] to what is inside it. Where
/// there is none (the picture viewer), nothing can be selected.
class SelectionScope extends InheritedNotifier<MessageSelection> {
  const SelectionScope({
    super.key,
    required MessageSelection selection,
    required super.child,
  }) : super(notifier: selection);

  /// The selection; the caller rebuilds when it changes.
  static MessageSelection? maybeOf(BuildContext context) =>
      context.dependOnInheritedWidgetOfExactType<SelectionScope>()?.notifier;

  /// The selection, without subscribing. For callbacks and menus.
  static MessageSelection? maybeRead(BuildContext context) =>
      context.getInheritedWidgetOfExactType<SelectionScope>()?.notifier;
}
