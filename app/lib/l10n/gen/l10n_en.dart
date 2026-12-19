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
  String get startFailed => 'FerryBeam couldn’t start.';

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
      'The data saved on this device is damaged or can’t be read by this version of FerryBeam, so it can’t be opened.';

  @override
  String get startFailedKeychain =>
      'FerryBeam couldn’t get the key that protects this device’s identity from this Mac’s keychain. Make sure you’re signed in to this Mac and it’s unlocked, then open FerryBeam again.';

  @override
  String get startFailedIdentityKey =>
      'This device’s identity doesn’t match the key saved in this Mac’s keychain, so FerryBeam can’t open it. This can happen after the Mac’s keychain is reset. You can start over on this Mac as a new device.';

  @override
  String get startFailedKeychainPhone =>
      'FerryBeam couldn’t get the key that protects this device’s identity from this iPhone’s keychain. If the iPhone was just restarted, unlock it once, then open FerryBeam again.';

  @override
  String get startFailedIdentityKeyPhone =>
      'This device’s identity doesn’t match the key saved in this iPhone’s keychain, so FerryBeam can’t open it. This can happen after moving to a new iPhone or restoring from a backup. You can start over on this iPhone as a new device.';

  @override
  String get resetData => 'Clear this device’s data and start over';

  @override
  String get resetDataTitle => 'Clear this device’s data?';

  @override
  String get resetDataBody =>
      'Everything FerryBeam keeps on this device will be deleted: history, settings, and received files. This can’t be undone. Files you saved elsewhere aren’t affected. You’ll need to pair this device with your other devices again.';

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
      'Everything FerryBeam keeps on this device will be deleted: history, settings, and received files. This can’t be undone. Files you saved elsewhere aren’t affected. You’ll need to pair this device with your other devices again. It’s best to first remove this device from the device list on one of your other devices.';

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
      'Free relays provided by the makers of iroh, the networking library FerryBeam uses. Speed is limited and availability isn’t guaranteed. Suitable for trying FerryBeam.';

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
      'The address must start with https://, for example https://relay.example.com';

  @override
  String get relayUrlInvalid => 'This isn’t a valid web address.';

  @override
  String get relayUrlHasQuery => 'Remove ? or # and everything after it.';

  @override
  String get relayTesting => 'Testing…';

  @override
  String relayTestOk(int ms) {
    return 'Connected. Responded in $ms ms.';
  }

  @override
  String get relayTestNotFound => 'This domain name can’t be found.';

  @override
  String get relayTestTimeout => 'No response within 6 seconds.';

  @override
  String get relayTestCertificate =>
      'The certificate isn’t valid, so a secure connection can’t be established.';

  @override
  String relayTestStatus(int status) {
    return 'The server responded ($status), but it doesn’t appear to be a relay.';
  }

  @override
  String get relayTestUnreachable => 'Couldn’t reach this server.';

  @override
  String get relaySwitchNote =>
      'Switching interrupts all connections for a few seconds. They reconnect automatically.';

  @override
  String get relaySwitchTitle => 'Switch relay now?';

  @override
  String get relaySwitchBusy =>
      'Files are being transferred. Switching interrupts the connections for a few seconds. Transfers pause, then resume where they stopped.';

  @override
  String get relaySwitchConfirm => 'Switch';

  @override
  String get errInsufficientSpace =>
      'Not enough disk space. Free up space, then select Try again. The transfer resumes where it stopped.';

  @override
  String get errTooLarge =>
      'This file is larger than 64 GiB, the maximum size for a single file, and can’t be sent.';

  @override
  String get fileHashMismatch =>
      'The received content didn’t match the original file and was discarded. You can try again.';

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
      'When two devices aren’t on the same network, they find each other and exchange data through this server (a relay). It only forwards encrypted data and can’t read it.';

  @override
  String get relayOfficialBody =>
      'Operated by FerryBeam. Speed is limited. It only forwards encrypted data.';

  @override
  String get serverLanOnly => 'None, local network only';

  @override
  String get serverLanOnlyBody =>
      'Doesn’t connect to any server. Only devices on the same Wi-Fi or local network, or nearby devices with Bluetooth on, can exchange data.';

  @override
  String get advancedSlowLine =>
      'Files over a slow connection (relay or Bluetooth)';

  @override
  String get slowLineIntro =>
      'When two devices can’t connect directly over a network, data goes through the relay or over Bluetooth, which is much slower. Text messages are small and can always be sent this way.';

  @override
  String get slowAuto => 'Automatic';

  @override
  String slowAutoBody(String limit) {
    return 'Files up to $limit are sent over a slow connection automatically. Larger files wait for a faster connection. Over Bluetooth, you can also send them right away. There’s no size limit on your own relay server.';
  }

  @override
  String get slowAsk => 'Ask each time';

  @override
  String slowAskBody(String size) {
    return 'You’re asked before a file larger than $size is sent over a slow connection.';
  }

  @override
  String get slowDirectOnly => 'Never, direct connection only';

  @override
  String get slowDirectOnlyBody =>
      'Files wait until the two devices can connect directly over a network, for example on the same Wi-Fi network. Bluetooth counts as a slow connection.';

  @override
  String get slowLanOnly =>
      'Can’t be changed when “None, local network only” is selected. Files over Bluetooth follow “Automatic”.';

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
  String get diagNoDevices => 'No other devices';

  @override
  String get diagPeerOffline => 'Offline';

  @override
  String get diagPeerDirect => 'Direct';

  @override
  String get diagPeerRelay => 'Relay';

  @override
  String get diagPeerBluetooth => 'Bluetooth';

  @override
  String get diagLog => 'Log (newest first)';

  @override
  String get diagCopyLog => 'Copy log';

  @override
  String get diagLogEmpty => 'No log entries.';

  @override
  String get routeDirect => 'Connected';

  @override
  String get routeRelay => 'Connected, slower';

  @override
  String get routeBluetooth => 'Connected, slower';

  @override
  String get routeOffline => 'Not connected';

  @override
  String get routeDirectDetail => 'Connected directly, at full speed.';

  @override
  String get routeRelayDetail =>
      'Connected through a server, which is slower. Both devices on the same Wi-Fi is much faster.';

  @override
  String get routeBluetoothDetail =>
      'Connected over Bluetooth because the device is nearby. This is slower. Both devices on the same Wi-Fi is much faster.';

  @override
  String get routeOfflineDetail =>
      'Can’t connect right now. Make sure FerryBeam is open on it and it’s online, or nearby with Bluetooth on.';

  @override
  String get useRelay => 'Send now (slower)';

  @override
  String get waitForDirect => 'Wait';

  @override
  String fileSlowQuestion(String device, String size, String eta) {
    return '$device can only be reached over a slow connection. This file is $size and will take about $eta. Send it now?';
  }

  @override
  String get fileWaitingFaster =>
      'Waiting for a faster connection. The transfer continues automatically.';

  @override
  String get fileWaitingFasterSetting =>
      'Waiting for a faster connection. Based on your settings, files are sent only when the two devices can connect directly over a network, for example on the same Wi-Fi network.';

  @override
  String get fileTooLargeForSlowLine =>
      'This file is too large for the current connection. Connect both devices to the same Wi-Fi network and the transfer starts automatically.';

  @override
  String get fileLargeWaitingFaster =>
      'This file is large and is waiting for a faster connection. Connect both devices to the same Wi-Fi network and the transfer starts automatically.';

  @override
  String fileSlowEta(String eta) {
    return 'The connection is slow. About $eta remaining. Connecting both devices to the same Wi-Fi network is much faster.';
  }

  @override
  String get fileSlowLong =>
      'The connection is slow, so this may take a long time. Connecting both devices to the same Wi-Fi network is much faster.';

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
    return '$name ($size) can only be transferred over a slow connection.';
  }

  @override
  String get pairInviteBody =>
      'Open FerryBeam on your other device, select “Join another device”, then scan this code or copy the pairing code below to that device.';

  @override
  String get pairCopyTicket => 'Copy pairing code';

  @override
  String get pairTicketCopied => 'Pairing code copied';

  @override
  String get pairTicketFailed => 'Couldn’t create a pairing code. Try again.';

  @override
  String get pairNewCode => 'Show new code';

  @override
  String get pairJoinBody =>
      'This device will be paired with the other device. Content already on this device stays on it.';

  @override
  String get pairOrPaste => 'Or paste the pairing code';

  @override
  String get pairInvalidTicket =>
      'This isn’t a FerryBeam pairing code. Copy it again from the other device.';

  @override
  String get pairJoinFailed =>
      'Couldn’t connect to the other device. Make sure FerryBeam is open on it and the code is still on screen. Pairing works best when both devices are on the same Wi-Fi network, or close together with Bluetooth on.';

  @override
  String get pairRequestBody =>
      'Allow only if you just scanned or pasted the pairing code on that device yourself.';

  @override
  String get scanNoPermission =>
      'Scanning requires camera access. Allow it in system settings, or paste the pairing code instead.';

  @override
  String get scanUnavailable =>
      'The camera isn’t available. Paste the pairing code instead.';

  @override
  String get errDetails => 'Details';

  @override
  String get errGeneric =>
      'Something went wrong and the action wasn’t completed. Try again later.';

  @override
  String get errInvalidArgument =>
      'The action wasn’t completed because some content isn’t valid. Check it and try again.';

  @override
  String get errTicketExpired =>
      'This pairing code has expired. Show a new code on the other device.';

  @override
  String get errTicketRefused =>
      'The other device didn’t accept this pairing code. It may already have been used. Show a new code and try again.';

  @override
  String get errPairingRejected =>
      'The other device declined the request to join.';

  @override
  String get errPairingTimeout =>
      'The other device didn’t respond. Select Allow on it, then try again.';

  @override
  String get errPairingInterrupted =>
      'Pairing wasn’t completed because the connection was lost. Show a new code on the other device and try again.';

  @override
  String get errAlreadyPaired =>
      'This device is already paired with other devices, so it can’t join by scanning another device’s code. Instead, on this device select Add device > Invite from this device to show a pairing code, then scan it with the new device.';

  @override
  String get errNotMember => 'That device is no longer in your device list.';

  @override
  String get errNotFound =>
      'This item can’t be found. It may have been deleted.';

  @override
  String get errInvalidState =>
      'This action isn’t available right now. Try again later.';

  @override
  String get errAlreadyRunning =>
      'FerryBeam is already running. Close the other one first.';

  @override
  String get errTooLargeGeneric => 'This content is too large to send.';

  @override
  String get errSourceGone =>
      'The original file was moved or deleted and can’t be sent.';

  @override
  String get errIdentity => 'Couldn’t read this device’s identity.';

  @override
  String get errKeychainUnavailable =>
      'Couldn’t get the key that protects this device’s identity from the keychain.';

  @override
  String get errIdentityKeyMismatch =>
      'This device’s identity doesn’t match the key saved in the keychain.';

  @override
  String get errStorage => 'Couldn’t read the data saved on this device.';

  @override
  String get errIo =>
      'Couldn’t read or write a file. Make sure there’s enough space and the save location is writable.';

  @override
  String get errNetwork =>
      'A network error occurred. Check your connection and try again.';

  @override
  String get errProtocol =>
      'The other device sent data this device can’t read. The two devices may be running different versions of FerryBeam. Update both to the latest version.';

  @override
  String get errCrypto =>
      'A received item couldn’t be verified and was ignored.';

  @override
  String get errUnsupported => 'This feature isn’t available yet.';

  @override
  String get errShutdown => 'FerryBeam is shutting down.';

  @override
  String get errNoSource =>
      'No device can provide this file right now. The download continues when the device that sent it is online.';

  @override
  String get errMailboxFull =>
      'One of your devices has been offline for a long time, and no more content can be held for it right now. It syncs automatically when it’s back online. No action is needed.';

  @override
  String get errMailboxForbidden =>
      'One of your devices can’t receive new content right now. It syncs automatically once it connects to this device. If it was removed, you can ignore this message.';

  @override
  String get leavingBanner =>
      'This device is being disconnected from your other devices. This completes once they’ve been notified. Until then, nothing new can be sent.';

  @override
  String get composerLeaving => 'Disconnecting. Sending is unavailable.';

  @override
  String get removedBanner =>
      'This device is no longer paired with your other devices. Content already on it is kept. To keep using it, add it again from one of your other devices.';

  @override
  String get notRecognizedBanner =>
      'Your other devices no longer recognize this device. To add it again, select Add device on one of your other devices.';

  @override
  String forkedBanner(String device) {
    return 'The records on $device don’t match your other devices. For security, remove it and add it again.';
  }

  @override
  String forkedRemove(String device) {
    return 'Remove $device';
  }

  @override
  String get gotIt => 'OK';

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
      'Connecting to the other device and waiting for confirmation. This can take up to a minute. Select Allow on the other device. If no prompt appears there, the two devices can’t connect. Connect both to the same Wi-Fi network, or bring them close together with Bluetooth on.';

  @override
  String get pairNoNetwork =>
      'This device isn’t connected to a network and can’t use Bluetooth, so it can’t reach the other device. Connect to Wi-Fi or mobile data. Or turn on Bluetooth, allow FerryBeam to use it, and bring both devices close together.';

  @override
  String get pairInviteNoNetwork =>
      'This device isn’t connected to a network and can’t use Bluetooth, so other devices can’t connect with this code. Connect to Wi-Fi or mobile data and show a new code, or turn on Bluetooth and allow FerryBeam to use it.';

  @override
  String get errRemoved =>
      'This device is no longer paired with your other devices. Content already on it is kept. To keep using it, add it again.';

  @override
  String get errNotRecognized =>
      'Your other devices no longer recognize this device. Add it again.';

  @override
  String get errMemberForked =>
      'One device’s records don’t match the others. For security, remove it in Devices and add it again.';

  @override
  String get errLogRewound =>
      'This device has fewer records than your other devices expect. It may have been restored from an old backup. To avoid errors, start over as a new device in Settings, then add it again.';

  @override
  String get errRemoveFailed => 'Couldn’t remove the device. Try again later.';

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
  String get loadingOlder => 'Loading earlier messages';

  @override
  String get addDevice => 'Add device';

  @override
  String get emptyAloneTitle => 'Add a second device';

  @override
  String get emptyAloneBody =>
      'FerryBeam transfers text and files between your own devices. At least two devices are required.';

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
  String get fileFailed => 'Download interrupted';

  @override
  String get devicesEmpty => 'This is your only device.';

  @override
  String get devicesFootnote =>
      'Messages are sent only to the devices you choose.';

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
      'It will no longer receive new content or sync with your other devices. Content already saved on it isn’t deleted. In rare cases, this device may need to be paired again afterward.';

  @override
  String get pairInviteTab => 'Invite from this device';

  @override
  String get pairJoinTab => 'Join another device';

  @override
  String get pairInviteFootnote =>
      'You’ll be asked to confirm on this device before a new device joins.';

  @override
  String pairExpiresIn(String time) {
    return 'Valid for $time';
  }

  @override
  String get pairScan => 'Scan code';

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
  String get pairReject => 'Decline';

  @override
  String get scanHint =>
      'Point the camera at the code shown on your other device';

  @override
  String get settingsDownloadSection => 'Receiving files';

  @override
  String get settingsAutoDownload => 'Download automatically';

  @override
  String get settingsAutoDownloadHint =>
      'Larger files download when you select Download.';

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
      'The address of your own ferrybeam-server. Leave empty to use the default server.';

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
      'FerryBeam starts in the system tray and can receive without an open window.';

  @override
  String get settingsAboutSection => 'About';

  @override
  String settingsVersion(String version) {
    return 'Version $version';
  }

  @override
  String get settingsLicenses => 'Open-source licenses';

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
  String get notifyRelayTitle => 'A large file is waiting for your decision';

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
  String get fileOpenFailed => 'The file couldn’t be opened.';

  @override
  String get fileNoAppTitle => 'Can’t open this file on this device';

  @override
  String get fileNoAppBody =>
      'No app on this device can display this type of file. Try opening it with another app, or save the file.';

  @override
  String get fileProgramTitle => 'This file may be a program';

  @override
  String get fileProgramBody =>
      'Opening it would run a program on your computer, so FerryBeam won’t open it. If you’re sure it’s safe, find it in its folder and open it yourself. Windows may ask you to confirm again.';

  @override
  String get fileSavedDone => 'Saved';

  @override
  String get fileSavedToPhotos => 'Saved to Photos';

  @override
  String get fileSaveFailed => 'The file couldn’t be saved.';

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
      'The file couldn’t be deleted. Try again later.';

  @override
  String imageCounter(int index, int count) {
    return '$index of $count';
  }

  @override
  String get imagePrevious => 'Previous';

  @override
  String get imageNext => 'Next';

  @override
  String get imageUnreadable => 'This image can’t be displayed here.';

  @override
  String get imageOpenInSystem => 'Open in system viewer';

  @override
  String get share => 'Share';

  @override
  String get saveToPhotos => 'Save to Photos';

  @override
  String get imageCopy => 'Copy image';

  @override
  String get imageCopied => 'Image copied';

  @override
  String get imageCopyFailed => 'This image couldn’t be copied.';

  @override
  String get settingsStorageSection => 'Storage';

  @override
  String storageUsed(String size) {
    return 'FerryBeam is using $size';
  }

  @override
  String get storageUnknown =>
      'Can’t determine how much space FerryBeam is using.';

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
      'Received files are kept in FerryBeam. To keep a file elsewhere, select Save on it.';

  @override
  String get storageExplainDesktop =>
      'Received files are kept in FerryBeam. To keep a file elsewhere, select Save as on it, or drag it to the desktop or a folder.';

  @override
  String get storageClearOld => 'Clear files older than 30 days';

  @override
  String get storageClearSaved => 'Clear all files you’ve already saved';

  @override
  String get storageClearOldTitle => 'Clear files older than 30 days?';

  @override
  String get storageClearOldBody =>
      'Files received more than 30 days ago will be deleted from FerryBeam on this device. Copies you saved elsewhere aren’t affected.';

  @override
  String get storageClearSavedTitle => 'Clear all files you’ve already saved?';

  @override
  String get storageClearSavedBody =>
      'Files you’ve already saved elsewhere will be deleted from FerryBeam on this device. The copies you saved aren’t affected.';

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
  String get storageNothing => 'No files to clear.';

  @override
  String get storageClearFailed => 'Couldn’t clear the files. Try again later.';

  @override
  String storageReminder(String size) {
    return 'FerryBeam is using $size. You can clear older files in Settings.';
  }

  @override
  String get storageReminderLowDisk =>
      'This device is running low on space. You can clear files received by FerryBeam in Settings.';

  @override
  String get storageReminderAction => 'Free up space';

  @override
  String get relayDownNotice =>
      'Can’t reach the server. You can only share with devices on the same Wi-Fi network, or nearby devices with Bluetooth on.';

  @override
  String get relayDownAction => 'Check settings';

  @override
  String get showInFolder => 'Show in folder';

  @override
  String get settingsAutostartMac => 'Open at login';

  @override
  String get settingsAutostartHintMac =>
      'FerryBeam starts in the menu bar and can receive without an open window.';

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
  String get timelineNoDevices => 'No other devices';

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
    return 'Delete these $count images';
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
  String get allDevices => 'All Devices';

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
  String get summaryPicture => 'Image';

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
    return '$device is no longer one of your devices, so nothing can be sent to it. Existing content can still be viewed and deleted.';
  }

  @override
  String get headerRemoved => 'No longer one of your devices';

  @override
  String get conversationEmptyTitle => 'No messages here yet';

  @override
  String conversationEmptyDevice(String device) {
    return 'Text and files you send here go only to $device.';
  }

  @override
  String get conversationEmptyAll =>
      'Text and files you send here go to all your devices at once.';

  @override
  String get deliveryWaiting => 'Waiting for it to come online';

  @override
  String get deliverySent => 'Sent';

  @override
  String get deliveryDelivered => 'Delivered';

  @override
  String get deliveryExpired => 'Not delivered';

  @override
  String get deliveryRefused => 'Couldn’t be sent';

  @override
  String get deliveryCancelled => 'Canceled';

  @override
  String deliveryCount(int done, int total) {
    return 'Delivered $done/$total';
  }

  @override
  String deliveryCountFailed(int count) {
    return '$count not delivered';
  }

  @override
  String get deliveryDetailsTitle => 'Delivery status';

  @override
  String get deleteEverywhere => 'Delete from all devices';

  @override
  String get deleteEverywhereTitle => 'Delete from all devices?';

  @override
  String get deleteEverywhereBody =>
      'It will be deleted from this device and from the devices that received it, along with the file kept in FerryBeam. Devices that haven’t received it yet won’t get it. Copies you saved elsewhere aren’t affected.';

  @override
  String picturesDeleteEverywhere(int count) {
    return 'Delete these $count images from all devices';
  }

  @override
  String picturesDeleteEverywhereTitle(int count) {
    return 'Delete these $count images from all devices?';
  }

  @override
  String get picturesDeleteEverywhereBody =>
      'They will be deleted from this device and from the devices that received them, along with the files kept in FerryBeam. Copies you saved elsewhere aren’t affected.';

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
    return 'Files will be sent to $device';
  }

  @override
  String get dropToSendHintChoose => 'Choose a device after dropping';

  @override
  String get noOtherDevice => 'No other devices yet. Add a device, then send.';

  @override
  String get sendMessage => 'Send message';

  @override
  String unreadCount(int count) {
    return '$count unread';
  }

  @override
  String fileSourcesLeft(String device) {
    return '$device is no longer one of your devices, so this file can’t be downloaded.';
  }
}
