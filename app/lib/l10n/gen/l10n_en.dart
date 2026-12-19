// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'l10n.dart';

// ignore_for_file: type=lint

/// The translations for English (`en`).
class L10nEn extends L10n {
  L10nEn([String locale = 'en']) : super(locale);

  @override
  String get navTimeline => 'Timeline';

  @override
  String get navDevices => 'Devices';

  @override
  String get navSettings => 'Settings';

  @override
  String get routeDirect => 'Direct';

  @override
  String get routeRelay => 'Relay';

  @override
  String get routeOffline => 'Offline';

  @override
  String get routeDirectDetail => 'Connected device to device';

  @override
  String get routeRelayDetail => 'Connected through the relay, speed limited';

  @override
  String get routeOfflineDetail => 'Not reachable right now';

  @override
  String lastSeen(String ago) {
    return 'Last seen $ago';
  }

  @override
  String get today => 'Today';

  @override
  String get yesterday => 'Yesterday';

  @override
  String get agoJustNow => 'just now';

  @override
  String agoMinutes(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n minutes ago',
      one: '1 minute ago',
    );
    return '$_temp0';
  }

  @override
  String agoHours(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n hours ago',
      one: '1 hour ago',
    );
    return '$_temp0';
  }

  @override
  String agoDays(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n days ago',
      one: '1 day ago',
    );
    return '$_temp0';
  }

  @override
  String remainingSeconds(int n) {
    return '$n s left';
  }

  @override
  String remainingMinutes(int n) {
    return '$n min left';
  }

  @override
  String remainingHours(int n) {
    return '$n h left';
  }

  @override
  String get thisDevice => 'This device';

  @override
  String get removedDevice => 'Removed device';

  @override
  String otherDevices(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: 'Other devices ($count)',
      zero: 'Other devices',
    );
    return '$_temp0';
  }

  @override
  String get cancel => 'Cancel';

  @override
  String get close => 'Close';

  @override
  String get save => 'Save';

  @override
  String get change => 'Change';

  @override
  String get copy => 'Copy';

  @override
  String get copied => 'Copied';

  @override
  String get delete => 'Delete';

  @override
  String get startFailed => 'FerryBeam could not start.';

  @override
  String uploadCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count files',
      one: '1 file',
    );
    return 'Sending $_temp0';
  }

  @override
  String get errPairingInterrupted =>
      'The connection dropped before pairing finished. Make a new code and try again.';

  @override
  String get errMailboxFull =>
      'A device has been offline for a long time and its server mailbox is full. It will catch up when it is back online.';

  @override
  String get errMailboxForbidden =>
      'The server would not deliver to a device. It may have been removed or not be set up yet; it will catch up over a direct connection.';

  @override
  String get shareConfirmTitle => 'Send to all your devices?';

  @override
  String preparingSend(int done, int total, int percent) {
    return 'Preparing to send $done of $total · $percent%';
  }

  @override
  String preparingSendOne(int percent) {
    return 'Preparing to send · $percent%';
  }

  @override
  String get preparingTitle => 'Preparing to send';

  @override
  String get startFailedStorage =>
      'The data saved on this device is from an older, incompatible version of FerryBeam, or it is damaged, so it cannot be opened.';

  @override
  String get resetData => 'Clear this device\'s data and start over';

  @override
  String get resetDataTitle => 'Clear this device\'s data?';

  @override
  String get resetDataBody =>
      'This removes this device\'s identity, timeline and settings. You will pair it with your other devices again. Files you already downloaded are not touched.';

  @override
  String get clear => 'Clear';

  @override
  String get retry => 'Try again';

  @override
  String get view => 'View';

  @override
  String get moreActions => 'More';

  @override
  String get composerHint => 'Send to your devices';

  @override
  String get composerHintDesktop =>
      'Send to your devices. Enter sends, Shift+Enter adds a line';

  @override
  String get attachFiles => 'Send files';

  @override
  String get send => 'Send';

  @override
  String get removeAttachment => 'Remove';

  @override
  String get sentText => 'Sent';

  @override
  String sentFiles(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count files sent',
      one: '1 file sent',
    );
    return '$_temp0';
  }

  @override
  String get dropToSend => 'Drop to send';

  @override
  String get dropToSendHint => 'The files go to all your devices';

  @override
  String get loadingOlder => 'Loading earlier entries';

  @override
  String get noOtherDevices =>
      'No other devices yet. Add one to start sending.';

  @override
  String get addDevice => 'Add a device';

  @override
  String get emptyTitle => 'Nothing here yet';

  @override
  String get emptyBody =>
      'Text and files you send from any of your devices show up here, on all of them.';

  @override
  String get emptyAloneTitle => 'Add your second device';

  @override
  String get emptyAloneBody =>
      'FerryBeam moves text and files between your own devices. It needs at least two.';

  @override
  String get deleteTitle => 'Delete this entry?';

  @override
  String get deleteBody =>
      'It disappears from the timeline on all your devices. Files already saved stay where they are.';

  @override
  String get download => 'Download';

  @override
  String get resume => 'Resume';

  @override
  String get useRelay => 'Use the relay';

  @override
  String get waitForDirect => 'Wait for direct';

  @override
  String get showInFolder => 'Show in folder';

  @override
  String filePartial(String progress) {
    return '$progress downloaded';
  }

  @override
  String fileWaitingFor(String device) {
    return 'Waiting for $device to come online';
  }

  @override
  String fileRelayQuestion(String device, String size) {
    return '$device is only reachable through the relay, which is speed limited. This file is $size.';
  }

  @override
  String fileWaitingDirect(String device) {
    return 'Paused until $device is reachable directly';
  }

  @override
  String fileSaved(String size) {
    return '$size, saved';
  }

  @override
  String fileSentFromHere(String size) {
    return '$size, sent from this device';
  }

  @override
  String fileSourceGone(String device) {
    return 'The original was moved or deleted on $device';
  }

  @override
  String get fileFailed => 'The download stopped';

  @override
  String get devicesEmpty => 'Only this device so far.';

  @override
  String get devicesFootnote =>
      'Everything you send goes to every device listed here, and to no one else.';

  @override
  String get deviceId => 'Device ID';

  @override
  String get copyId => 'Copy device ID';

  @override
  String get rename => 'Rename';

  @override
  String get renameTitle => 'Rename this device';

  @override
  String get renameHint => 'For example: Desk PC';

  @override
  String get remove => 'Remove';

  @override
  String removeTitle(String device) {
    return 'Remove $device?';
  }

  @override
  String get removeBody =>
      'It stops receiving anything new and can no longer sync with your other devices. What it has already saved stays on it. In rare cases this device may need to be paired again afterwards.';

  @override
  String get pairInviteTab => 'Invite from this device';

  @override
  String get pairJoinTab => 'Join another device';

  @override
  String get pairInviteBody =>
      'Open FerryBeam on the new device, choose \"Join another device\", then scan this code or paste the ticket.';

  @override
  String get pairInviteFootnote =>
      'You will be asked to confirm here before the new device is let in.';

  @override
  String pairExpiresIn(String time) {
    return 'Valid for $time';
  }

  @override
  String get pairNewCode => 'Show a new code';

  @override
  String get pairCopyTicket => 'Copy ticket';

  @override
  String get pairTicketCopied => 'Ticket copied';

  @override
  String get pairTicketFailed => 'Could not create a pairing code.';

  @override
  String get pairJoinBody =>
      'This device leaves the group it is in now and joins the other device\'s. Its timeline is kept and shared with the new group.';

  @override
  String get pairScan => 'Scan the code';

  @override
  String get pairOrPaste => 'Or paste the ticket';

  @override
  String get pairJoin => 'Join';

  @override
  String get pairJoining => 'Joining';

  @override
  String get pairJoined => 'Joined. Your devices are syncing.';

  @override
  String get pairInvalidTicket =>
      'This is not a FerryBeam ticket. Copy it again from the other device.';

  @override
  String get pairJoinFailed =>
      'Could not reach the other device. Check that its code is still on screen.';

  @override
  String pairRequestTitle(String device) {
    return '$device wants to join';
  }

  @override
  String get pairRequestBody =>
      'Allow it only if you just scanned or pasted the code on that device yourself.';

  @override
  String get pairAccept => 'Allow';

  @override
  String get pairReject => 'Refuse';

  @override
  String get scanHint =>
      'Point the camera at the code shown on your other device';

  @override
  String get scanNoPermission =>
      'FerryBeam needs the camera to scan the code. Allow it in system settings, or paste the ticket instead.';

  @override
  String get scanUnavailable =>
      'The camera is not available. Paste the ticket instead.';

  @override
  String get settingsRelaySection =>
      'When a device is only reachable through the relay';

  @override
  String get policyStandard => 'Ask for large files';

  @override
  String get policyStandardBody =>
      'Text and files under 20 MB go through the relay. Larger files pause and ask you first.';

  @override
  String get policyDirectOnly => 'Files only on a direct connection';

  @override
  String get policyDirectOnlyBody =>
      'Text still syncs through the relay. Files wait until the devices reach each other directly.';

  @override
  String get policyOffline => 'No servers at all';

  @override
  String get policyOfflineBody =>
      'Nothing leaves your local network. Devices find each other only on the same Wi-Fi or hotspot.';

  @override
  String get settingsDownloadSection => 'Receiving files';

  @override
  String get settingsAutoDownload => 'Download automatically';

  @override
  String get settingsAutoDownloadHint =>
      'Larger files wait until you tap Download.';

  @override
  String get autoDownloadNever => 'Never';

  @override
  String get autoDownloadAlways => 'Any size';

  @override
  String autoDownloadUpTo(String size) {
    return 'Up to $size';
  }

  @override
  String get settingsDownloadDir => 'Save files to';

  @override
  String get settingsServerSection => 'Servers';

  @override
  String get settingsRelayUrl => 'Relay';

  @override
  String get settingsRelayUrlHint =>
      'Address of your own iroh relay. Leave empty to use the default one.';

  @override
  String get settingsServerUrl => 'Mailbox and push server';

  @override
  String get settingsServerUrlHint =>
      'Address of your own ferrybeam-server. Leave empty to use the default one.';

  @override
  String get settingsDefault => 'Default';

  @override
  String get settingsUseDefault => 'Use default';

  @override
  String get settingsUrlInvalid => 'Enter an address that starts with https://';

  @override
  String get settingsServerUnused =>
      'Not used while \"No servers at all\" is selected.';

  @override
  String get settingsComputerSection => 'This computer';

  @override
  String get settingsAutostart => 'Start with Windows';

  @override
  String get settingsAutostartHint =>
      'FerryBeam starts in the tray, so it can receive without a window open.';

  @override
  String get settingsAboutSection => 'About';

  @override
  String settingsVersion(String version) {
    return 'Version $version';
  }

  @override
  String get settingsDiagnostics => 'Connection self-check';

  @override
  String get settingsDiagnosticsHint =>
      'Starts the network layer and shows what it can reach.';

  @override
  String get settingsLicenses => 'Open-source licences';

  @override
  String get trayShow => 'Open FerryBeam';

  @override
  String get trayQuit => 'Quit';

  @override
  String notifyItems(int count) {
    return '$count new entries';
  }

  @override
  String get notifySaved => 'File saved';

  @override
  String get notifyRelayTitle => 'A large file is waiting for your answer';

  @override
  String notifyRelayBody(String name, String size) {
    return '$name ($size) can only come through the relay right now.';
  }

  @override
  String transferCount(int count) {
    return '$count files';
  }

  @override
  String get transferWaiting => 'Waiting for a connection';

  @override
  String get probeTitle => 'Connection self-check';

  @override
  String get probeRun => 'Run again';

  @override
  String get probeRunning => 'Starting the network layer';

  @override
  String get probeEndpointId => 'Endpoint ID';

  @override
  String get probeRelay => 'Relay';

  @override
  String get probeRelayNone => 'No relay connection';

  @override
  String get probeDirectAddrs => 'Direct addresses';

  @override
  String get probeSockets => 'Bound sockets';

  @override
  String get probeElapsed => 'Time to relay';

  @override
  String get probeStream => 'Event stream from Rust';

  @override
  String get probeStreamWaiting => 'Waiting for the first event';

  @override
  String get probeStorage => 'Download folder write test';

  @override
  String get probeDiagnostics => 'Warnings from the network layer';

  @override
  String get probeNone => 'None';

  @override
  String get probeFailed => 'The network layer did not start';
}
