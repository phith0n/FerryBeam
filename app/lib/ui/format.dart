import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../l10n/gen/l10n.dart';
import 'widgets/adaptive.dart';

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

/// A size the user picks or a limit: whole gigabytes and megabytes without
/// decimals ("10 MB", not "10.0 MB").
String formatRoundBytes(int bytes) {
  const mb = 1024 * 1024;
  const gb = 1024 * mb;
  if (bytes > 0 && bytes % gb == 0) return '${bytes ~/ gb} GB';
  return bytes % mb == 0 ? '${bytes ~/ mb} MB' : formatBytes(bytes);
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

/// The `intl` locale for dates in [locale] (a language tag). intl has no
/// `zh_Hant` dates and would use Simplified Chinese ones (周六), so
/// Traditional Chinese takes Taiwan's (週六).
String _dates(String locale) => locale == 'zh-Hant' ? 'zh_TW' : locale;

String formatClock(DateTime time, String locale) =>
    DateFormat.Hm(_dates(locale)).format(time);

/// "Today", "Yesterday", or a date.
String formatDay(L10n l, DateTime day, DateTime now, String locale) {
  final a = DateTime(day.year, day.month, day.day);
  final b = DateTime(now.year, now.month, now.day);
  final diff = b.difference(a).inDays;
  if (diff == 0) return l.today;
  if (diff == 1) return l.yesterday;
  if (a.year == b.year) return DateFormat.MMMEd(_dates(locale)).format(day);
  return DateFormat.yMMMEd(_dates(locale)).format(day);
}

/// A full date: "Dec 27, 2026".
String formatDate(DateTime day, String locale) =>
    DateFormat.yMMMd(_dates(locale)).format(day);

/// When the newest message of a conversation was sent, as a list shows it:
/// the time today, "Yesterday", or the date.
String formatListTime(L10n l, DateTime time, DateTime now, String locale) {
  final a = DateTime(time.year, time.month, time.day);
  final b = DateTime(now.year, now.month, now.day);
  final diff = b.difference(a).inDays;
  if (diff == 0) return formatClock(time, locale);
  if (diff == 1) return l.yesterday;
  if (a.year == b.year) return DateFormat.MMMd(_dates(locale)).format(time);
  return DateFormat.yMMMd(_dates(locale)).format(time);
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
  'invalid_argument' => l.errInvalidArgument,
  'invalid_ticket' => l.pairInvalidTicket,
  'ticket_expired' => l.errTicketExpired,
  'ticket_refused' => l.errTicketRefused,
  'pairing_rejected' => l.errPairingRejected,
  'pairing_timeout' => l.errPairingTimeout,
  'pairing_unreachable' => l.pairJoinFailed,
  'pairing_interrupted' => l.errPairingInterrupted,
  'pairing_busy' => l.errPairingBusy,
  'not_member' => l.errNotMember,
  'no_recipients' => l.noOtherDevice,
  'not_found' => l.errNotFound,
  'invalid_state' => l.errInvalidState,
  'data_dir_locked' => l.errAlreadyRunning,
  'too_large' => l.errTooLargeGeneric,
  'source_unavailable' => l.errSourceGone,
  'hash_mismatch' => l.fileHashMismatch,
  'key_protector' => l.errIdentity,
  // macOS key protection (rust/src/keys.rs): never offers a reset.
  'keychain_unavailable' => l.errKeychainUnavailable,
  'identity_key_mismatch' => l.errIdentityKeyMismatch,
  'storage' => l.errStorage,
  'io' => l.errIo,
  'network' => l.errNetwork,
  'protocol' => l.errProtocol,
  'crypto' => l.errCrypto,
  'unsupported' => l.errUnsupported,
  'shutdown' => l.errShutdown,
  'removed_from_circle' => l.errRemoved,
  'no_source' => l.errNoSource,
  'mailbox_full' => l.errMailboxFull,
  'mailbox_forbidden' => l.errMailboxForbidden,
  'insufficient_space' => l.errInsufficientSpace,
  // The app's own refusal (AppController), not the core's.
  'update_required' => l.updateRequiredNotice,
  _ => null,
};

/// [localizedError], or a plain "something went wrong" for codes without
/// wording; the raw message belongs behind "Details", never in front.
String errorText(L10n l, String code) =>
    localizedError(l, code) ?? l.errGeneric;

/// Shows an error as a snackbar: what happened and what to do, with the
/// raw code and message one tap away under "Details".
void showErrorSnackBar(
  BuildContext context,
  String code,
  String message, {
  String? fallback,
}) {
  final l = L10n.of(context);
  final messenger = ScaffoldMessenger.of(context);
  messenger.showSnackBar(
    SnackBar(
      content: Text(localizedError(l, code) ?? fallback ?? l.errGeneric),
      // Flutter keeps a snackbar with an action up until it is dismissed;
      // on a phone that covers the composer and holds back later notices.
      persist: false,
      duration: const Duration(seconds: 6),
      action: SnackBarAction(
        label: l.errDetails,
        onPressed: () => showFbDialog<void>(
          context: context,
          builder: (context) => FbAlertDialog(
            title: Text(l.errDetails),
            content: SelectableText('$code\n$message'),
            actions: [
              FbDialogAction(
                label: l.close,
                onPressed: () => Navigator.of(context).pop(),
              ),
            ],
          ),
        ),
      ),
    ),
  );
}

/// What to show for a failed download; [code] is the core's error code.
String fileFailureText(L10n l, String? code) => switch (code) {
  'insufficient_space' => l.errInsufficientSpace,
  'too_large' => l.errTooLarge,
  'hash_mismatch' => l.fileHashMismatch,
  _ => l.fileFailed,
};

/// Coarse time left on a slow line: whole minutes, then fives, then hours.
/// Unknown or very low rates (and anything past two days) are "a long
/// time" rather than a number that jumps around.
String formatEta(L10n l, int remainingBytes, int bytesPerSecond) {
  if (bytesPerSecond < 50 * 1024) return l.etaLong;
  final seconds = remainingBytes / bytesPerSecond;
  if (seconds < 60) return l.etaUnderMinute;
  final minutes = (seconds / 60).ceil();
  if (minutes < 10) return l.etaMinutes(minutes);
  if (minutes < 90) return l.etaMinutes(((minutes + 4) ~/ 5) * 5);
  final hours = seconds / 3600;
  if (hours > 48) return l.etaLong;
  return l.etaHours(hours.round());
}
