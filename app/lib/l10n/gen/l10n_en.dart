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
  String get select => 'Select';

  @override
  String selectedCount(int count) {
    return '$count selected';
  }

  @override
  String get forward => 'Forward';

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
  String get resetDevice => 'Reset this device';

  @override
  String get resetDeviceTitle => 'Reset this device?';

  @override
  String get resetDeviceBody =>
      'This device leaves your other devices, and everything FerryBeam keeps on it is deleted: history, settings, and received files. This can’t be undone. Files you saved elsewhere aren’t affected. To use FerryBeam here again, pair this device again.';

  @override
  String get resetDeviceConfirm => 'Reset';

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
      'Connected through a server, which is slower. Connecting to the same Wi-Fi network is faster.';

  @override
  String get routeBluetoothDetail =>
      'Connected over Bluetooth, which is slower. Connecting to the same Wi-Fi network is faster.';

  @override
  String get routeOfflineDetail =>
      'Can’t connect. Make sure FerryBeam is open on that device and it is online, or nearby with Bluetooth on.';

  @override
  String get routeRelayDetailWeb =>
      'Connected through a server. A browser always connects this way, so files move more slowly than between the apps.';

  @override
  String get routeOfflineDetailWeb =>
      'Can’t connect. A browser can be reached only while the FerryBeam web page is open in it and it is online.';

  @override
  String get useRelay => 'Send now (slower)';

  @override
  String fileSlowQuestion(String eta) {
    return 'This file is large and the connection is slow. It will take about $eta. The transfer starts automatically on a faster connection.';
  }

  @override
  String get fileWaitingFaster =>
      'Waiting for a faster connection. The transfer continues automatically.';

  @override
  String get fileWaitingFasterSetting =>
      'Waiting for a direct connection. With the current setting, files are sent only when the two devices are connected directly.';

  @override
  String get fileTooLargeForSlowLine =>
      'This file is too large for the current connection. Connect both devices to the same Wi-Fi network and the transfer starts automatically.';

  @override
  String fileSlowEta(String eta) {
    return 'The connection is slow. About $eta remaining. Connecting to the same Wi-Fi network is faster.';
  }

  @override
  String get fileSlowLong =>
      'The connection is slow, so this may take a long time. Connecting to the same Wi-Fi network is faster.';

  @override
  String fileSlowEtaWeb(String eta) {
    return 'The other device is a web browser, so this is slower. About $eta remaining.';
  }

  @override
  String get fileSlowLongWeb =>
      'The other device is a web browser, so this is slower and may take a long time.';

  @override
  String fileSlowQuestionWeb(String eta) {
    return 'This file is large and comes from a web browser, which is slower. It will take about $eta. It is sent only if you select “Send now (slower)”.';
  }

  @override
  String get fileWaitingWeb =>
      'The other device is a web browser, which is always slower. This file is sent only if you select “Send now (slower)”.';

  @override
  String get fileTooLargeWeb =>
      'This file is too large to send to or from the web version. To send it, use the FerryBeam app on that device instead.';

  @override
  String get fileDirectOnlyWeb =>
      'This file can’t be received. Your setting allows files only over a direct connection, and a web browser never connects that way.';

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
  String get pairCopyTicket => 'Copy pairing code';

  @override
  String get pairHowTo =>
      'Open Add device on both devices, then scan one device’s code with the other, or paste its pairing code.';

  @override
  String get pairCodeHidden => 'Pairing code, partly hidden';

  @override
  String get pairAdd => 'Add';

  @override
  String get pairAdding => 'Adding';

  @override
  String pairAdded(String device) {
    return 'Added “$device”';
  }

  @override
  String get pairTicketCopied => 'Pairing code copied';

  @override
  String get pairTicketFailed => 'Couldn’t create a pairing code. Try again.';

  @override
  String get pairOrPaste => 'Paste the pairing code from the other device';

  @override
  String get pairInvalidTicket =>
      'This isn’t a FerryBeam pairing code. Copy it again from the other device.';

  @override
  String get pairJoinFailed =>
      'Couldn’t connect to the other device. Make sure it is still on the Add device page, and connect both devices to the same Wi-Fi network, or bring them close together and turn on Bluetooth.';

  @override
  String get pairJoinFailedBluetooth =>
      'This device is offline, so it looked for the other device over Bluetooth but couldn’t find it. Bring the two devices close together, make sure Bluetooth is on for both, and keep the other one on the Add device page.';

  @override
  String get pairRequestBody =>
      'Allow only if you just pasted this device’s pairing code on that device yourself.';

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
      'The pairing code has expired. Scan or copy it again.';

  @override
  String get errTicketRefused =>
      'The pairing code is invalid. It may have been used or is no longer valid. Scan or copy it again.';

  @override
  String get errPairingRejected =>
      'The other device declined the request to join.';

  @override
  String get errPairingTimeout =>
      'The other device didn’t respond. Select Allow on it, then try again.';

  @override
  String get errPairingInterrupted =>
      'The connection to the other device was lost, so pairing wasn’t completed. Keep the other device on the Add device page and try again.';

  @override
  String get errPairingInterruptedBluetooth =>
      'The Bluetooth connection to the other device was lost, so pairing wasn’t completed. Bring the two devices closer together and try again.';

  @override
  String get errPairingBusy =>
      'Another attempt to add a device is still in progress. Wait a few seconds, then try again.';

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
  String get removedBanner =>
      'This device is no longer paired with your other devices. Content already on it is kept. Add it again to keep using it.';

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
  String get pairNoNetwork =>
      'No network connection, and Bluetooth is unavailable. Connect to a network, or allow FerryBeam to use Bluetooth in Settings.';

  @override
  String get pairInviteNoNetwork =>
      'No network connection, and Bluetooth is unavailable, so other devices cannot connect to this one. Connect to a network, or allow FerryBeam to use Bluetooth in Settings.';

  @override
  String get errRemoved =>
      'This device is no longer paired with your other devices. Add it again to keep using it.';

  @override
  String get errRemoveFailed => 'Couldn’t remove the device. Try again later.';

  @override
  String get retry => 'Try again';

  @override
  String get view => 'View';

  @override
  String get moreActions => 'More';

  @override
  String get attachFiles => 'Add files';

  @override
  String get pickPhotos => 'Photos';

  @override
  String get pickFiles => 'Files';

  @override
  String get photosAsOriginals => 'Send photos as originals';

  @override
  String get photosAsOriginalsHint => 'Not converted, not resized';

  @override
  String originalSize(String size) {
    return 'Original $size';
  }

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
  String sentMessages(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count messages sent',
      one: '1 message sent',
    );
    return '$_temp0';
  }

  @override
  String get dropToSend => 'Drop to send';

  @override
  String get dropToAdd => 'Drop to add files';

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
  String get pairScan => 'Scan code';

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
  String get settingsAutoDownload => 'Download automatically';

  @override
  String get settingsAutoDownloadHint =>
      'Larger files download when you select Download.';

  @override
  String get settingsAutoDownloadHintAll =>
      'Every file downloads as soon as it arrives.';

  @override
  String get settingsAutoDownloadHintNever =>
      'Files download when you select Download.';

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
  String get fileProgramBodyLinux =>
      'Opening it would run a program on your computer, so FerryBeam won’t open it. If you’re sure it’s safe, find it in its folder and open it yourself.';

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
  String get storageExplainSaveAs =>
      'Received files are kept in FerryBeam. To keep a file elsewhere, select Save as on it.';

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
  String get settingsAutostartLinux => 'Start when you sign in';

  @override
  String get settingsAutostartHintLinux =>
      'FerryBeam starts in the background and can receive without an open window.';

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
  String picturesReceived(int done, int total) {
    return '$done of $total received';
  }

  @override
  String picturesNotDownloaded(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count images not downloaded',
      one: '1 image not downloaded',
    );
    return '$_temp0';
  }

  @override
  String picturesGone(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count images are no longer available',
      one: '1 image is no longer available',
    );
    return '$_temp0';
  }

  @override
  String picturesForward(int count) {
    return 'Forward these $count images';
  }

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
  String get platformWeb => 'Web browser';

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
  String get conversationPin => 'Pin';

  @override
  String get conversationUnpin => 'Unpin';

  @override
  String get conversationPinned => 'Pinned';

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
  String get deleteConversation => 'Delete conversation';

  @override
  String deleteConversationTitle(String device) {
    return 'Delete the conversation with $device?';
  }

  @override
  String get deleteConversationBody =>
      'All its messages and the files received in it will be deleted from this device. This can’t be undone. Files you saved elsewhere aren’t affected.';

  @override
  String get deleteConversationConfirm => 'Delete';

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
  String get deleteHereTitle => 'Delete from this device?';

  @override
  String get deleteHereBody =>
      'The file kept in FerryBeam is deleted too, and other devices that already have it aren’t affected.';

  @override
  String get deleteEverywhere => 'Delete from all devices';

  @override
  String get deleteEverywhereTitle => 'Delete from all devices?';

  @override
  String get deleteEverywhereBody =>
      'The file kept in FerryBeam is deleted too, and devices that haven’t received it yet won’t get it.';

  @override
  String picturesDeleteTitle(int count) {
    return 'Delete these $count images from this device?';
  }

  @override
  String get picturesDeleteBody =>
      'The files kept in FerryBeam are deleted too, and other devices that already have them aren’t affected.';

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
      'The files kept in FerryBeam are deleted too, and devices that haven’t received them yet won’t get them.';

  @override
  String messagesDeleteTitle(int count) {
    return 'Delete $count messages from this device?';
  }

  @override
  String messagesDeleteEverywhereTitle(int count) {
    return 'Delete $count messages from all devices?';
  }

  @override
  String get targetTitle => 'Send to which device?';

  @override
  String targetOne(String device) {
    return 'Send to $device?';
  }

  @override
  String targetDeviceCount(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count devices',
      one: '1 device',
    );
    return '$_temp0';
  }

  @override
  String targetFiles(int count, String size) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count files',
      one: '1 file',
    );
    return '$_temp0 · $size';
  }

  @override
  String targetMessages(int count) {
    String _temp0 = intl.Intl.pluralLogic(
      count,
      locale: localeName,
      other: '$count messages',
      one: '1 message',
    );
    return '$_temp0';
  }

  @override
  String dropToSendHintTo(String device) {
    return 'Then press Send to send them to $device';
  }

  @override
  String get dropToSendHintAll =>
      'Then press Send to send them to all your devices';

  @override
  String dropToSendHintNow(String device) {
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

  @override
  String get settingsDeviceName => 'Device name';

  @override
  String get settingsFilesSection => 'Files';

  @override
  String get slowFilesTitle => 'When the connection is slow';

  @override
  String slowFilesAsk(String size) {
    return 'Ask above $size';
  }

  @override
  String get slowFilesAlways => 'Don’t ask';

  @override
  String get slowFilesWait => 'Always wait';

  @override
  String get slowFilesAskHint =>
      'Smaller files are sent right away. Larger ones wait for a faster connection, or select “Send now (slower)” on the file.';

  @override
  String get slowFilesAlwaysHint =>
      'Files of any size are sent right away, only more slowly.';

  @override
  String get slowFilesWaitHint =>
      'Files wait for a faster connection, for example on the same Wi-Fi. Text is always sent.';

  @override
  String slowFilesCap(String cap) {
    return 'Files larger than $cap always wait for a faster connection.';
  }

  @override
  String get settingsMessagesSection => 'Messages';

  @override
  String get settingsEnterSends => 'Press Enter to send';

  @override
  String get settingsEnterSendsOn => 'Shift+Enter starts a new line.';

  @override
  String settingsEnterSendsOff(String keys) {
    return 'Enter starts a new line. $keys sends.';
  }

  @override
  String get settingsNotifyMessages => 'Notify about new messages';

  @override
  String get settingsNotifyMessagesOn =>
      'Shown when the FerryBeam window isn’t in front.';

  @override
  String get settingsNotifyMessagesOff =>
      'Requests to add a device are still shown.';

  @override
  String get settingsNotificationContent => 'Show content in notifications';

  @override
  String get settingsNotificationContentOn =>
      'Notifications show the text or the file name.';

  @override
  String get settingsNotificationContentOff =>
      'Notifications show only which device it came from.';

  @override
  String get settingsAppearanceSection => 'Appearance';

  @override
  String get settingsTheme => 'Theme';

  @override
  String get settingsLanguage => 'Language';

  @override
  String get followSystem => 'Follow system';

  @override
  String get themeLight => 'Light';

  @override
  String get themeDark => 'Dark';

  @override
  String get advancedRestoreDefaults => 'Restore defaults';

  @override
  String get advancedMailboxIntro =>
      'Holds encrypted messages for devices that are offline and wakes phones up. This is a different server from the connection server.';

  @override
  String get advancedMailboxAddress => 'Address';

  @override
  String get renameDuplicate => 'Another device already has this name';

  @override
  String get notifyNewMessage => 'New message';

  @override
  String updateBanner(String version) {
    return 'FerryBeam $version is available.';
  }

  @override
  String get updateInstall => 'Update';

  @override
  String get updateLater => 'Later';

  @override
  String updateDownloading(int percent) {
    return 'Downloading update… $percent%';
  }

  @override
  String get updateInstalling => 'Installing. FerryBeam will reopen by itself.';

  @override
  String get updateFailed =>
      'The update didn’t finish. Please try again later.';

  @override
  String get updateCheck => 'Check for updates';

  @override
  String get updateChecking => 'Checking…';

  @override
  String get updateUpToDate => 'FerryBeam is up to date.';

  @override
  String get updateCheckFailed =>
      'Couldn’t check for updates. Check your connection and try again.';

  @override
  String updateAvailable(String version) {
    return 'Version $version is available';
  }

  @override
  String get advancedUpdates => 'Updates';

  @override
  String get autoUpdateCheck => 'Check for updates automatically';

  @override
  String get autoUpdateCheckOn =>
      'FerryBeam tells you when a new version is available.';

  @override
  String get autoUpdateCheckOff =>
      'FerryBeam still tells you about important updates. You can also check under Settings > About.';

  @override
  String updateBannerImportant(String version) {
    return 'Important update: FerryBeam $version is available.';
  }

  @override
  String updateBannerRequired(String version) {
    return 'Update to FerryBeam $version to keep sending.';
  }

  @override
  String get updateRequiredNotice =>
      'This version of FerryBeam can no longer send. Update to keep sending.';

  @override
  String get updateNotes => 'What’s new';

  @override
  String updateNotesTitle(String version) {
    return 'What’s new in $version';
  }

  @override
  String get plusCardBody => 'Faster transfers, larger files';

  @override
  String get plusOn => 'Plus is on';

  @override
  String plusActiveUntil(String date) {
    return 'Active until $date';
  }

  @override
  String get plusHeadline => 'Send faster. Send bigger.';

  @override
  String get plusTagline => 'Smooth even across different networks';

  @override
  String get plusFaster => 'Faster between networks';

  @override
  String get plusFasterBody =>
      'When your devices aren’t on the same Wi-Fi, files arrive sooner.';

  @override
  String get plusLarger => 'Larger files';

  @override
  String get plusLargerBody =>
      'Send larger files when your devices are on different networks.';

  @override
  String get plusDevices => 'All your devices';

  @override
  String get plusDevicesBody => 'Turn it on once. Paired devices get it too.';

  @override
  String get plusFreeNote =>
      'On the same Wi-Fi, FerryBeam is already at full speed, and free.';

  @override
  String get plusHaveCode => 'I have an activation code';

  @override
  String plusFilesUpTo(String size) {
    return 'Files up to $size';
  }

  @override
  String get plusOnDevices => 'On all your devices';

  @override
  String get plusAnotherCode => 'Enter another code';

  @override
  String get plusCode => 'Activation code';

  @override
  String get plusAddCode => 'Another code extends the time.';

  @override
  String get plusTurnOn => 'Turn on Plus';

  @override
  String get plusExtend => 'Extend Plus';

  @override
  String get plusCodeInvalid =>
      'This code isn’t valid. It may be mistyped, expired or already used.';

  @override
  String get plusCodeFailed =>
      'The code couldn’t be checked. Check your internet connection and try again in a moment.';

  @override
  String get plusActivated => 'Your other devices get it automatically.';
}
