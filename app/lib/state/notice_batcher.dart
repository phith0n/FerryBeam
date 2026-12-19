import 'dart:async';

import '../backend/backend.dart';
import 'app_controller.dart';

/// Collects the system notifications for new messages and finished
/// downloads for a moment and shows them together, so a burst (several
/// pictures sent at once arrive in several passes, and each finishes its
/// download on its own) makes one notification per conversation instead of
/// one per file.
///
/// The shell hands it only what it would have notified about (the app in the
/// background, notifications for messages on). It decides when and with
/// which items; [showArrivals] and [showDownloads] word the notification.
///
/// Rules:
/// * everything collected is shown once nothing new came for [quietPeriod],
///   and at the latest [maxDelay] after the first collected notice;
/// * arrivals: one [IncomingNotice] per conversation, with every item
///   collected for it in timeline order and the sender of the newest;
/// * a finished download whose arrival is still collected is covered by that
///   arrival's notification; other finished downloads are shown together;
/// * when the app is in the foreground at that moment, nothing is shown: the
///   user is looking at it.
class NoticeBatcher {
  NoticeBatcher({
    required this.inForeground,
    required this.showArrivals,
    required this.showDownloads,
  });

  /// How long nothing new has to come before the collected notices are
  /// shown.
  static const quietPeriod = Duration(milliseconds: 1500);

  /// The longest a collected notice waits, also while new ones keep coming.
  /// It must stay below 5 seconds: iOS keeps the app running in the
  /// background only until 5 seconds after the last transfer (the shell's
  /// `setTransferStatus`, see "iOS background time" in
  /// docs/development/app.md), and a notification still waiting here when
  /// the app is suspended would be shown only when it runs again.
  static const maxDelay = Duration(seconds: 4);

  /// Whether the app is in front when the collected notices are due.
  final bool Function() inForeground;

  /// Shows one conversation's arrivals: called once per conversation.
  final void Function(IncomingNotice notice) showArrivals;

  /// Shows finished downloads not covered by an arrival, oldest first.
  final void Function(List<FileItem> files) showDownloads;

  /// Collected arrivals per conversation, in the order first seen.
  final _arrivals = <Scope, _Arrivals>{};
  final _downloads = <ItemId, FileItem>{};
  Timer? _quiet;
  Timer? _cap;

  /// Whether anything is waiting to be shown.
  bool get isPending => _arrivals.isNotEmpty || _downloads.isNotEmpty;

  /// Collects [notice]; any other kind of [Notice] is ignored.
  void add(Notice notice) {
    switch (notice) {
      case IncomingNotice(:final items) when items.isEmpty:
        return;
      case IncomingNotice():
        _arrivals.putIfAbsent(notice.scope, _Arrivals.new).add(notice);
      case DownloadedNotice(:final item):
        if (!_arrivalPending(item.id)) _downloads[item.id] = item;
      default:
        return;
    }
    _quiet?.cancel();
    _quiet = Timer(quietPeriod, flush);
    _cap ??= Timer(maxDelay, flush);
  }

  bool _arrivalPending(ItemId id) =>
      _arrivals.values.any((a) => a.items.containsKey(id));

  /// Shows what was collected (unless the app is in front) and starts over.
  void flush() {
    _cancelTimers();
    final arrivals = [..._arrivals.entries];
    final downloads = [..._downloads.values];
    _arrivals.clear();
    _downloads.clear();
    if (arrivals.isEmpty && downloads.isEmpty) return;
    if (inForeground()) return;
    for (final MapEntry(key: scope, value: collected) in arrivals) {
      showArrivals(collected.toNotice(scope));
    }
    if (downloads.isNotEmpty) {
      downloads.sort((a, b) => ItemId.byTimeline(a.id, b.id));
      showDownloads(downloads);
    }
  }

  /// Forgets what was collected without showing it.
  void dispose() {
    _cancelTimers();
    _arrivals.clear();
    _downloads.clear();
  }

  void _cancelTimers() {
    _quiet?.cancel();
    _quiet = null;
    _cap?.cancel();
    _cap = null;
  }
}

/// One conversation's collected arrivals.
class _Arrivals {
  final items = <ItemId, TimelineItem>{};

  /// The notice that brought the newest item: its sender titles the
  /// notification.
  IncomingNotice? newest;

  void add(IncomingNotice notice) {
    for (final item in notice.items) {
      items[item.id] = item;
    }
    final last = notice.items.last;
    final before = newest?.items.last;
    if (before == null || ItemId.byTimeline(last.id, before.id) >= 0) {
      newest = notice;
    }
  }

  IncomingNotice toNotice(Scope scope) {
    final list = items.values.toList()
      ..sort((a, b) => ItemId.byTimeline(a.id, b.id));
    return IncomingNotice(list, newest?.from, scope: scope);
  }
}
