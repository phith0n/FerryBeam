import 'package:intl/intl.dart';

import '../l10n/gen/l10n.dart';

/// 1536 -> "1.5 KB". Binary units, one decimal below 100.
String formatBytes(int bytes) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  var value = bytes.toDouble();
  var unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  final text = unit == 0 || value >= 100
      ? value.round().toString()
      : value.toStringAsFixed(1);
  return '$text ${units[unit]}';
}

/// "312 / 842 MB": both numbers in the unit of the total.
String formatProgressBytes(int received, int total) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  var divisor = 1.0;
  var unit = 0;
  while (total / divisor >= 1024 && unit < units.length - 1) {
    divisor *= 1024;
    unit++;
  }
  String part(int v) {
    final value = v / divisor;
    return unit == 0 || value >= 100
        ? value.round().toString()
        : value.toStringAsFixed(1);
  }

  return '${part(received)} / ${part(total)} ${units[unit]}';
}

String formatRate(int bytesPerSecond) => '${formatBytes(bytesPerSecond)}/s';

/// Remaining time for a transfer, or null when it cannot be estimated.
String? formatRemaining(L10n l, int remainingBytes, int bytesPerSecond) {
  if (bytesPerSecond <= 0) return null;
  final seconds = (remainingBytes / bytesPerSecond).ceil();
  if (seconds < 60) return l.remainingSeconds(seconds);
  if (seconds < 3600) return l.remainingMinutes((seconds / 60).ceil());
  return l.remainingHours((seconds / 3600).ceil());
}

String formatClock(DateTime time, String locale) =>
    DateFormat.Hm(locale).format(time);

/// "Today", "Yesterday", or a date.
String formatDay(L10n l, DateTime day, DateTime now, String locale) {
  final a = DateTime(day.year, day.month, day.day);
  final b = DateTime(now.year, now.month, now.day);
  final diff = b.difference(a).inDays;
  if (diff == 0) return l.today;
  if (diff == 1) return l.yesterday;
  if (a.year == b.year) return DateFormat.MMMEd(locale).format(day);
  return DateFormat.yMMMEd(locale).format(day);
}

/// "3 hours ago" style, for "last seen".
String formatAgo(L10n l, DateTime then, DateTime now) {
  final d = now.difference(then);
  if (d.inMinutes < 1) return l.agoJustNow;
  if (d.inMinutes < 60) return l.agoMinutes(d.inMinutes);
  if (d.inHours < 24) return l.agoHours(d.inHours);
  return l.agoDays(d.inDays);
}

/// Wording for core error codes the user can do something about; `null`
/// means "show the backend's (English) message".
String? localizedError(L10n l, String code) => switch (code) {
  'invalid_ticket' => l.pairInvalidTicket,
  'pairing_interrupted' => l.errPairingInterrupted,
  'mailbox_full' => l.errMailboxFull,
  'mailbox_forbidden' => l.errMailboxForbidden,
  _ => null,
};
