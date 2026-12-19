// ignore: unused_import
import 'package:intl/intl.dart' as intl;

import 'l10n.dart';

// ignore_for_file: type=lint

/// The translations for English (`en`).
class L10nEn extends L10n {
  L10nEn([String locale = 'en']) : super(locale);

  @override
  String get navDevices => 'Devices';

  @override
  String get navSettings => 'Settings';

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
      'The data saved on this device can\'t be read by this version of FerryBeam, or it is damaged, so it cannot be opened.';

  @override
  String get startFailedKeychain =>
      'FerryBeam could not get the key that protects this device’s identity from this Mac’s keychain. Make sure you are signed in to this Mac and it is unlocked, then open FerryBeam again.';

  @override
  String get startFailedIdentityKey =>
      'This device’s identity does not match the key saved in this Mac’s keychain, so FerryBeam cannot open it. This can happen after the Mac’s keychain was reset. You can start over on this Mac as a new device.';

  @override
  String get startFailedKeychainPhone =>
      'FerryBeam could not get the key that protects this device’s identity from this iPhone’s keychain. If the iPhone has just restarted, unlock it once, then open FerryBeam again.';

  @override
  String get startFailedIdentityKeyPhone =>
      'This device’s identity does not match the key saved in this iPhone’s keychain, so FerryBeam cannot open it. This can happen after moving to a new iPhone or restoring one from a backup. You can start over on this iPhone as a new device.';

  @override
  String get resetData => 'Clear this device\'s data and start over';

  @override
  String get resetDataTitle => 'Clear this device\'s data?';

  @override
  String get resetDataBody =>
      'Everything FerryBeam keeps on this device will be deleted: its history, settings and the files it has received. This cannot be undone. Files you already saved somewhere else are not affected. You will then need to pair it with your other devices again.';

  @override
  String get resetAsNewDevice =>
      'Clear this computer’s data and start over as a new device';

  @override
  String get resetAsNewDevicePhone =>
      'Clear this iPhone’s data and start over as a new device';

  @override
  String get resetAsNewDeviceTitle => 'Start over as a new device?';

  @override
  String get resetAsNewDeviceBody =>
      'Everything FerryBeam keeps on this device will be deleted: its history, settings and the files it has received. This cannot be undone. Files you already saved somewhere else are not affected. You will then need to pair it with your other devices again. We suggest removing this device from the device list on one of your other devices first.';

  @override
  String get resetAsNewDeviceConfirm => 'Clear and start over';

  @override
  String get clear => 'Clear';

  @override
  String get relayOfficial => 'FerryBeam relay';

  @override
  String get relayIroh => 'iroh public relays';

  @override
  String get relayIrohBody =>
      'Free relays from the makers of iroh, the networking library FerryBeam is built on. Speed-limited and not guaranteed to stay up. Fine for trying FerryBeam out.';

  @override
  String get relayCustom => 'Your own relay';

  @override
  String get relayCustomBody => 'A relay server you run yourself.';

  @override
  String get relayCustomUse => 'Use this address';

  @override
  String get relayCustomTest => 'Test connection';

  @override
  String get relayUrlEmpty => 'Enter the address of your relay server.';

  @override
  String get relayUrlNotHttps =>
      'The address has to start with https://, for example https://relay.example.com';

  @override
  String get relayUrlInvalid => 'This is not a valid web address.';

  @override
  String get relayUrlHasQuery => 'Leave out anything from ? or # onwards.';

  @override
  String get relayTesting => 'Testing…';

  @override
  String relayTestOk(int ms) {
    return 'Reachable. It answered in $ms ms.';
  }

  @override
  String get relayTestNotFound => 'This domain name does not exist.';

  @override
  String get relayTestTimeout => 'No answer within 6 seconds.';

  @override
  String get relayTestCertificate =>
      'Its certificate is not valid, so a secure connection is not possible.';

  @override
  String relayTestStatus(int status) {
    return 'A server answered ($status), but it does not behave like a relay.';
  }

  @override
  String get relayTestUnreachable => 'Could not reach this server.';

  @override
  String get relaySwitchNote =>
      'Switching drops every connection for a few seconds; they come back on their own.';

  @override
  String get relaySwitchTitle => 'Switch relay now?';

  @override
  String get relaySwitchBusy =>
      'Files are on their way. Switching drops the connections for a few seconds; the transfers pause and then continue where they stopped.';

  @override
  String get relaySwitchConfirm => 'Switch';

  @override
  String get errInsufficientSpace =>
      'Not enough disk space. Free up some space and tap Try again; it picks up where it stopped.';

  @override
  String get errTooLarge =>
      'This file is larger than 64 GiB, the most FerryBeam can send in one file.';

  @override
  String get fileHashMismatch =>
      'What arrived did not match the original, so it was thrown away. Try again.';

  @override
  String get changeSetting => 'Change setting';

  @override
  String get connectionCustom => 'Custom';

  @override
  String get advancedSettings => 'Advanced settings';

  @override
  String get advancedServer => 'Connection server';

  @override
  String get advancedServerIntro =>
      'When two devices are not on the same network, they find each other and exchange data through this server (a relay). It only passes on encrypted data and cannot read it.';

  @override
  String get relayOfficialBody =>
      'Run by FerryBeam, with a speed limit. It only passes on encrypted data.';

  @override
  String get serverLanOnly => 'None, local network only';

  @override
  String get serverLanOnlyBody =>
      'No servers at all. Only devices on the same Wi-Fi or local network can reach each other.';

  @override
  String get advancedSlowLine => 'Files over a slow line (relay)';

  @override
  String get slowLineIntro =>
      'When two devices cannot connect directly, data takes the long way through the relay, which is much slower. Text messages are small and always may.';

  @override
  String get slowAuto => 'Automatic';

  @override
  String slowAutoBody(String limit) {
    return 'Files up to $limit go through the relay by themselves; larger ones wait for a faster line. No size limit on your own relay server.';
  }

  @override
  String get slowAsk => 'Ask me each time';

  @override
  String slowAskBody(String size) {
    return 'Before a file over $size goes through the relay, you decide.';
  }

  @override
  String get slowDirectOnly => 'Never, only over a direct connection';

  @override
  String get slowDirectOnlyBody =>
      'Files wait until the two devices can connect directly, for example on the same Wi-Fi.';

  @override
  String get slowLanOnly =>
      'Not used while “None, local network only” is selected.';

  @override
  String get diagTitle => 'Connection diagnostics';

  @override
  String get diagEntryHint =>
      'The relay, the path to each device, and the network log.';

  @override
  String get diagStatus => 'Current status';

  @override
  String get diagRelaySetting => 'Relay setting';

  @override
  String get diagRelayUrl => 'Relay URL';

  @override
  String get diagRelayConnection => 'Relay connection';

  @override
  String get diagConnected => 'Connected';

  @override
  String get diagNotConnected => 'Not connected';

  @override
  String get diagDevices => 'Devices';

  @override
  String get diagNoDevices => 'No other devices yet';

  @override
  String get diagPeerOffline => 'Offline';

  @override
  String get diagPeerDirect => 'Direct';

  @override
  String get diagPeerRelay => 'Relay';

  @override
  String get diagLog => 'Log (newest first)';

  @override
  String get diagCopyLog => 'Copy log';

  @override
  String get diagLogEmpty => 'No log yet.';

  @override
  String get routeDirect => 'Connected';

  @override
  String get routeRelay => 'Connected, slower';

  @override
  String get routeOffline => 'Not connected';

  @override
  String get routeDirectDetail => 'Good connection, full speed.';

  @override
  String get routeRelayDetail =>
      'Works, but slower. Both devices on the same Wi-Fi is much faster.';

  @override
  String get routeOfflineDetail =>
      'Can’t reach it now. Check that FerryBeam is open on it and it is online.';

  @override
  String get useRelay => 'Send now (slower)';

  @override
  String get waitForDirect => 'Wait for a faster line';

  @override
  String fileSlowQuestion(String device, String size, String eta) {
    return '$device can only be reached over a slow line right now. This file is $size; expect about $eta. Send it now?';
  }

  @override
  String get fileWaitingFaster =>
      'Waiting for a faster line; it continues by itself.';

  @override
  String get fileWaitingFasterSetting =>
      'Waiting for a faster line. Your setting sends files only when the two devices can connect directly, for example on the same Wi-Fi.';

  @override
  String get fileTooLargeForSlowLine =>
      'This file is too large for the current line. Put both devices on the same Wi-Fi and it starts by itself.';

  @override
  String fileSlowEta(String eta) {
    return 'The line is slow right now; about $eta to go. Both devices on the same Wi-Fi is much faster.';
  }

  @override
  String get fileSlowLong =>
      'The line is slow right now, so this may take a while. Both devices on the same Wi-Fi is much faster.';

  @override
  String get etaUnderMinute => 'less than a minute';

  @override
  String etaMinutes(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n minutes',
      one: '1 minute',
    );
    return '$_temp0';
  }

  @override
  String etaHours(int n) {
    String _temp0 = intl.Intl.pluralLogic(
      n,
      locale: localeName,
      other: '$n hours',
      one: '1 hour',
    );
    return '$_temp0';
  }

  @override
  String get etaLong => 'a long time';

  @override
  String notifyRelayBody(Object name, Object size) {
    return '$name ($size) can only come over a slow line right now.';
  }

  @override
  String get pairInviteBody =>
      'Open FerryBeam on your other device, tap “Join another device” and scan this code, or copy the pairing code below over to it.';

  @override
  String get pairCopyTicket => 'Copy pairing code';

  @override
  String get pairTicketCopied => 'Pairing code copied';

  @override
  String get pairTicketFailed => 'Could not create a pairing code. Try again.';

  @override
  String get pairNewCode => 'Show a new code';

  @override
  String get pairJoinBody =>
      'This device will be linked with the other one. What is already on it stays on it.';

  @override
  String get pairOrPaste => 'Or paste the pairing code';

  @override
  String get pairInvalidTicket =>
      'This is not a FerryBeam pairing code. Copy it again from the other device.';

  @override
  String get pairJoinFailed =>
      'Could not reach the other device. Check that FerryBeam is open on it and the code is still on screen; it works most easily with both on the same Wi-Fi.';

  @override
  String get pairRequestBody =>
      'Only allow it if you just scanned or pasted the code on that device yourself.';

  @override
  String get scanNoPermission =>
      'Scanning needs the camera. Allow it in system settings, or paste the pairing code instead.';

  @override
  String get scanUnavailable =>
      'The camera is not available. Paste the pairing code instead.';

  @override
  String get errDetails => 'Details';

  @override
  String get errGeneric =>
      'Something went wrong and it did not finish. Try again in a moment.';

  @override
  String get errInvalidArgument =>
      'That did not work: something in it is not accepted. Check it and try again.';

  @override
  String get errTicketExpired =>
      'This pairing code has expired. Show a new one on the other device.';

  @override
  String get errTicketRefused =>
      'The other device did not accept this pairing code; it may have been used already. Show a new code and try again.';

  @override
  String get errPairingRejected => 'The other device said no.';

  @override
  String get errPairingTimeout =>
      'The other device did not answer. Tap Allow on it and try again.';

  @override
  String get errPairingInterrupted =>
      'Pairing did not finish because the connection dropped. Show a new code on the other device and try again.';

  @override
  String get errAlreadyPaired =>
      'This device is already linked with other devices, so it can\'t join by scanning another code. Do it the other way round: on this device tap “Add a device” → “Invite from this device” to show its code, and scan that with the new device.';

  @override
  String get errNotMember =>
      'That device is no longer in your list of devices.';

  @override
  String get errNotFound => 'This entry is gone; it may have been deleted.';

  @override
  String get errInvalidState =>
      'That is not possible right now. Try again in a moment.';

  @override
  String get errAlreadyRunning =>
      'FerryBeam is already running. Close the other one first.';

  @override
  String get errTooLargeGeneric => 'This is too large to send.';

  @override
  String get errSourceGone =>
      'The original file was moved or deleted, so it cannot be sent.';

  @override
  String get errIdentity => 'This device’s identity could not be read.';

  @override
  String get errKeychainUnavailable =>
      'The key that protects this device’s identity could not be taken from the keychain.';

  @override
  String get errIdentityKeyMismatch =>
      'This device’s identity does not match the key saved in the keychain.';

  @override
  String get errStorage => 'The data saved on this device could not be read.';

  @override
  String get errIo =>
      'Reading or writing a file failed. Check that there is enough space and the save location is writable.';

  @override
  String get errNetwork =>
      'There was a network problem. Check the connection and try again.';

  @override
  String get errProtocol =>
      'The other device sent something this one does not understand; their FerryBeam versions may differ. Update both to the latest version.';

  @override
  String get errCrypto =>
      'Something that arrived could not be verified and was ignored.';

  @override
  String get errUnsupported => 'This is not available yet.';

  @override
  String get errShutdown => 'FerryBeam is shutting down.';

  @override
  String get errNoSource =>
      'No device can provide this file right now. It continues once the device that sent it is online.';

  @override
  String get errMailboxFull =>
      'One of your devices has been away for a long time and cannot hold more for now. It catches up by itself once it is back.';

  @override
  String get errMailboxForbidden =>
      'One of your devices cannot receive new items for now. It catches up once it connects to this one; if it was removed, ignore this.';

  @override
  String get leavingBanner =>
      'This device is being disconnected from your other devices. It finishes once they have heard about it; until then nothing new can be sent.';

  @override
  String get composerLeaving =>
      'Disconnecting, so nothing can be sent right now.';

  @override
  String get removedBanner =>
      'This device is no longer linked with your other devices. Everything already on it is still here. To keep using it, add it again from one of your other devices.';

  @override
  String get notRecognizedBanner =>
      'Your other devices no longer recognise this one. Add it again: tap “Add a device” on one of your other devices.';

  @override
  String forkedBanner(String device) {
    return 'The records of $device do not match what your other devices have. To be safe, remove it and add it again.';
  }

  @override
  String forkedRemove(String device) {
    return 'Remove $device';
  }

  @override
  String get gotIt => 'Got it';

  @override
  String removing(String device) {
    return 'Removing $device…';
  }

  @override
  String removedDone(String device) {
    return '$device removed';
  }

  @override
  String get pairJoinWaiting =>
      'Connecting to the other device and waiting for it to confirm; this can take up to half a minute. Tap Allow on it. If nothing appears there, the two devices can\'t reach each other: put them on the same Wi-Fi.';

  @override
  String get pairNoNetwork =>
      'This device isn\'t connected to any network (Wi-Fi or mobile data), so it can\'t reach the other one. Turn one on: the two devices need to be on the same Wi-Fi, or both online.';

  @override
  String get pairInviteNoNetwork =>
      'This device isn\'t connected to any network, so the other device can\'t reach it with this code. Turn on Wi-Fi or mobile data, then show a new code.';

  @override
  String get errRemoved =>
      'This device is no longer linked with your other devices. Everything on it is still here; add it again to keep using it.';

  @override
  String get errNotRecognized =>
      'Your other devices no longer recognise this one. Add it again.';

  @override
  String get errMemberForked =>
      'One device’s records do not match the others. To be safe, remove it under Devices and add it again.';

  @override
  String get errLogRewound =>
      'This device has fewer records than your other devices remember. It may have been restored from an old backup. To avoid problems, start over as a new device in Settings, then add it again.';

  @override
  String get errRemoveFailed =>
      'That device could not be removed. Try again in a moment.';

  @override
  String get retry => 'Try again';

  @override
  String get view => 'View';

  @override
  String get moreActions => 'More';

  @override
  String get attachFiles => 'Send files';

  @override
  String get pickPhotos => 'Photos';

  @override
  String get pickFiles => 'Files';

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
  String get loadingOlder => 'Loading earlier entries';

  @override
  String get addDevice => 'Add a device';

  @override
  String get emptyAloneTitle => 'Add your second device';

  @override
  String get emptyAloneBody =>
      'FerryBeam moves text and files between your own devices. It needs at least two.';

  @override
  String get download => 'Download';

  @override
  String get resume => 'Resume';

  @override
  String filePartial(String progress) {
    return '$progress downloaded';
  }

  @override
  String fileWaitingFor(String device) {
    return 'Waiting for $device to come online';
  }

  @override
  String fileSaved(String size) {
    return '$size, received';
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
      'Messages only go to the devices you send them to, never anywhere else.';

  @override
  String get deviceId => 'Device ID';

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
  String get pairInviteFootnote =>
      'You will be asked to confirm here before the new device is let in.';

  @override
  String pairExpiresIn(String time) {
    return 'Valid for $time';
  }

  @override
  String get pairScan => 'Scan the code';

  @override
  String get pairJoin => 'Join';

  @override
  String get pairJoining => 'Joining';

  @override
  String get pairJoined => 'Joined. Your devices are syncing.';

  @override
  String pairRequestTitle(String device) {
    return '$device wants to join';
  }

  @override
  String get pairAccept => 'Allow';

  @override
  String get pairReject => 'Refuse';

  @override
  String get scanHint =>
      'Point the camera at the code shown on your other device';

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
  String get settingsLicenses => 'Open-source licences';

  @override
  String get trayShow => 'Open FerryBeam';

  @override
  String get trayQuit => 'Quit';

  @override
  String notifyItems(int count) {
    return '$count new messages';
  }

  @override
  String get notifySaved => 'File saved';

  @override
  String get notifyRelayTitle => 'A large file is waiting for your answer';

  @override
  String transferCount(int count) {
    return '$count files';
  }

  @override
  String get transferWaiting => 'Waiting for a connection';

  @override
  String get fileSaveAs => 'Save as…';

  @override
  String get fileSave => 'Save';

  @override
  String get fileOpenWith => 'Open with another app';

  @override
  String get fileOpenFailed => 'The file couldn\'t be opened.';

  @override
  String get fileNoAppTitle => 'Can\'t open this file here';

  @override
  String get fileNoAppBody =>
      'This device has no app that shows this kind of file. You can try another app, or save the file.';

  @override
  String get fileProgramTitle => 'This file may be a program';

  @override
  String get fileProgramBody =>
      'Opening it would run something on your computer, so FerryBeam won\'t open it for you. If you\'re sure it\'s safe, find it in its folder and open it yourself. Windows may check it with you once more.';

  @override
  String get fileSavedDone => 'Saved';

  @override
  String get fileSavedToPhotos => 'Saved to Photos';

  @override
  String get fileSaveFailed => 'The file couldn\'t be saved.';

  @override
  String exportFreeSpace(String size) {
    return 'Saved. Delete this file from FerryBeam to free up $size?';
  }

  @override
  String get keepInFerryBeam => 'Keep';

  @override
  String get deleteFromFerryBeam => 'Delete from FerryBeam';

  @override
  String get fileRemovedLocal => 'Deleted from FerryBeam';

  @override
  String get fileRemoveFailed =>
      'The file couldn\'t be deleted. Please try again later.';

  @override
  String imageCounter(int index, int count) {
    return '$index of $count';
  }

  @override
  String get imagePrevious => 'Previous';

  @override
  String get imageNext => 'Next';

  @override
  String get imageUnreadable => 'This picture can\'t be shown here.';

  @override
  String get imageOpenInSystem => 'Open with the system viewer';

  @override
  String get share => 'Share';

  @override
  String get saveToPhotos => 'Save to Photos';

  @override
  String get imageCopy => 'Copy image';

  @override
  String get imageCopied => 'Image copied';

  @override
  String get imageCopyFailed => 'This picture couldn\'t be copied.';

  @override
  String get settingsStorageSection => 'Storage';

  @override
  String storageUsed(String size) {
    return 'FerryBeam is using $size';
  }

  @override
  String get storageUnknown =>
      'Can\'t tell how much space FerryBeam is using right now.';

  @override
  String storageFileCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count files',
      one: '1 file',
    );
    return '$_temp0';
  }

  @override
  String storageDeviceFree(String size) {
    return '$size free on this device';
  }

  @override
  String get storageExplain =>
      'Files you receive are kept inside FerryBeam. To keep one somewhere else, tap Save on it.';

  @override
  String get storageExplainDesktop =>
      'Files you receive are kept inside FerryBeam. To keep one somewhere else, choose Save as on it, or drag it to your desktop or a folder.';

  @override
  String get storageClearOld => 'Clear files older than 30 days';

  @override
  String get storageClearSaved => 'Clear all files you\'ve already saved';

  @override
  String get storageClearOldTitle => 'Clear files older than 30 days?';

  @override
  String get storageClearOldBody =>
      'Files received more than 30 days ago will be deleted from FerryBeam on this device. Copies you saved somewhere else stay where they are.';

  @override
  String get storageClearSavedTitle => 'Clear files you\'ve already saved?';

  @override
  String get storageClearSavedBody =>
      'Files you\'ve already saved somewhere else will be deleted from FerryBeam on this device. The copies you saved stay where they are.';

  @override
  String storageFrees(String size) {
    return 'This frees up $size.';
  }

  @override
  String get storageClear => 'Clear';

  @override
  String storageCleared(String size) {
    return 'Freed up $size';
  }

  @override
  String get storageNothing => 'There\'s nothing to clear.';

  @override
  String get storageClearFailed =>
      'Couldn\'t clear the files. Please try again later.';

  @override
  String storageReminder(String size) {
    return 'FerryBeam is using $size. You can clear older files in Settings.';
  }

  @override
  String get storageReminderLowDisk =>
      'This device is running out of space. You can clear files FerryBeam has received in Settings.';

  @override
  String get storageReminderAction => 'Clear up space';

  @override
  String get relayDownNotice =>
      'Can\'t reach the server. For now you can only share with devices on the same Wi-Fi.';

  @override
  String get relayDownAction => 'Check settings';

  @override
  String get showInFolder => 'Show in folder';

  @override
  String get settingsAutostartMac => 'Open at login';

  @override
  String get settingsAutostartHintMac =>
      'FerryBeam starts in the menu bar, so it can receive without a window open.';

  @override
  String get menuSettings => 'Settings…';

  @override
  String get menuFile => 'File';

  @override
  String get menuCloseWindow => 'Close Window';

  @override
  String timelineOnline(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count devices online',
      one: '1 device online',
    );
    return '$_temp0';
  }

  @override
  String get timelineAllOffline => 'Your other devices are offline';

  @override
  String get timelineNoDevices => 'No other devices yet';

  @override
  String newEntries(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count new messages',
      one: '1 new message',
    );
    return '$_temp0';
  }

  @override
  String get jumpToLatest => 'Back to latest';

  @override
  String picturesDelete(int count) {
    return 'Delete these $count pictures';
  }

  @override
  String get platformWindows => 'Windows PC';

  @override
  String get platformMac => 'Mac';

  @override
  String get platformLinux => 'Linux computer';

  @override
  String get platformAndroid => 'Android phone or tablet';

  @override
  String get platformIphone => 'iPhone or iPad';

  @override
  String get platformCli => 'Command-line program';

  @override
  String get detailStatus => 'Connection';

  @override
  String get detailLastSeen => 'Last seen';

  @override
  String get removeDevice => 'Remove this device';

  @override
  String get showAll => 'Show all';

  @override
  String get fullText => 'Full text';

  @override
  String fileSendingTo(String device) {
    return 'Sending to $device';
  }

  @override
  String get listSeparator => ', ';

  @override
  String get done => 'Done';

  @override
  String get navMessages => 'Messages';

  @override
  String get allDevices => 'All devices';

  @override
  String get allDevicesHint => 'Send to all your devices at once';

  @override
  String get conversationNoMessages => 'No messages yet';

  @override
  String get conversationRemoved => 'Removed';

  @override
  String summaryFrom(String device, String text) {
    return '$device: $text';
  }

  @override
  String get summaryPicture => 'Picture';

  @override
  String composerHintTo(String device) {
    return 'Message $device';
  }

  @override
  String get composerHintAll => 'Send to all your devices';

  @override
  String get composerAlone => 'Add a device to start sending';

  @override
  String composerReadOnly(String device) {
    return '$device is no longer one of your devices, so nothing can be sent to it. What is here can still be read and deleted.';
  }

  @override
  String get headerRemoved => 'No longer one of your devices';

  @override
  String get conversationEmptyTitle => 'Nothing here yet';

  @override
  String conversationEmptyDevice(String device) {
    return 'What you send here goes to $device only.';
  }

  @override
  String get conversationEmptyAll =>
      'What you send here goes to all your devices at once.';

  @override
  String get deliveryWaiting => 'Waiting for it to come online';

  @override
  String get deliveryMailed => 'Sent';

  @override
  String get deliveryDelivered => 'Delivered';

  @override
  String get deliveryFetched => 'Received';

  @override
  String get deliveryExpired => 'Not delivered';

  @override
  String get deliveryRefused => 'Couldn\'t be sent';

  @override
  String get deliveryCancelled => 'Cancelled';

  @override
  String deliveryCount(int done, int total) {
    return 'Delivered $done/$total';
  }

  @override
  String deliveryCountFailed(int count) {
    return '$count not delivered';
  }

  @override
  String get deliveryDetailsTitle => 'Who has it';

  @override
  String get deleteEverywhere => 'Delete from all devices';

  @override
  String get deleteEverywhereTitle => 'Delete from all devices?';

  @override
  String get deleteEverywhereBody =>
      'It disappears from this device and from the devices it was sent to, and FerryBeam\'s copy of the file goes too. A device that has not received it yet will not get it. Copies you saved somewhere else stay where they are.';

  @override
  String picturesDeleteEverywhere(int count) {
    return 'Delete these $count pictures from all devices';
  }

  @override
  String picturesDeleteEverywhereTitle(int count) {
    return 'Delete these $count pictures from all devices?';
  }

  @override
  String get picturesDeleteEverywhereBody =>
      'They disappear from this device and from the devices they were sent to, and FerryBeam\'s copies of the files go too. Copies you saved somewhere else stay where they are.';

  @override
  String get targetTitle => 'Send to which device?';

  @override
  String targetOne(String device) {
    return 'Send to $device?';
  }

  @override
  String targetAllBody(int count) {
    return '$count devices at once';
  }

  @override
  String dropToSendHintTo(String device) {
    return 'The files go to $device';
  }

  @override
  String get dropToSendHintChoose => 'You\'ll choose which device next';

  @override
  String get noOtherDevice =>
      'There\'s no other device yet. Add one first, then send.';

  @override
  String get sendMessage => 'Send a message';

  @override
  String unreadCount(int count) {
    return '$count unread';
  }

  @override
  String fileSourcesLeft(String device) {
    return '$device is no longer one of your devices, so this file can\'t be downloaded any more.';
  }
}
