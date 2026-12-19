import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_localizations/flutter_localizations.dart';
import 'package:intl/intl.dart' as intl;

import 'l10n_en.dart';
import 'l10n_zh.dart';

// ignore_for_file: type=lint

/// Callers can lookup localized strings with an instance of L10n
/// returned by `L10n.of(context)`.
///
/// Applications need to include `L10n.delegate()` in their app's
/// `localizationDelegates` list, and the locales they support in the app's
/// `supportedLocales` list. For example:
///
/// ```dart
/// import 'gen/l10n.dart';
///
/// return MaterialApp(
///   localizationsDelegates: L10n.localizationsDelegates,
///   supportedLocales: L10n.supportedLocales,
///   home: MyApplicationHome(),
/// );
/// ```
///
/// ## Update pubspec.yaml
///
/// Please make sure to update your pubspec.yaml to include the following
/// packages:
///
/// ```yaml
/// dependencies:
///   # Internationalization support.
///   flutter_localizations:
///     sdk: flutter
///   intl: any # Use the pinned version from flutter_localizations
///
///   # Rest of dependencies
/// ```
///
/// ## iOS Applications
///
/// iOS applications define key application metadata, including supported
/// locales, in an Info.plist file that is built into the application bundle.
/// To configure the locales supported by your app, you’ll need to edit this
/// file.
///
/// First, open your project’s ios/Runner.xcworkspace Xcode workspace file.
/// Then, in the Project Navigator, open the Info.plist file under the Runner
/// project’s Runner folder.
///
/// Next, select the Information Property List item, select Add Item from the
/// Editor menu, then select Localizations from the pop-up menu.
///
/// Select and expand the newly-created Localizations item then, for each
/// locale your application supports, add a new item and select the locale
/// you wish to add from the pop-up menu in the Value field. This list should
/// be consistent with the languages listed in the L10n.supportedLocales
/// property.
abstract class L10n {
  L10n(String locale)
    : localeName = intl.Intl.canonicalizedLocale(locale.toString());

  final String localeName;

  static L10n of(BuildContext context) {
    return Localizations.of<L10n>(context, L10n)!;
  }

  static const LocalizationsDelegate<L10n> delegate = _L10nDelegate();

  /// A list of this localizations delegate along with the default localizations
  /// delegates.
  ///
  /// Returns a list of localizations delegates containing this delegate along with
  /// GlobalMaterialLocalizations.delegate, GlobalCupertinoLocalizations.delegate,
  /// and GlobalWidgetsLocalizations.delegate.
  ///
  /// Additional delegates can be added by appending to this list in
  /// MaterialApp. This list does not have to be used at all if a custom list
  /// of delegates is preferred or required.
  static const List<LocalizationsDelegate<dynamic>> localizationsDelegates =
      <LocalizationsDelegate<dynamic>>[
        delegate,
        GlobalMaterialLocalizations.delegate,
        GlobalCupertinoLocalizations.delegate,
        GlobalWidgetsLocalizations.delegate,
      ];

  /// A list of this localizations delegate's supported locales.
  static const List<Locale> supportedLocales = <Locale>[
    Locale('en'),
    Locale('zh'),
  ];

  /// No description provided for @navDevices.
  ///
  /// In en, this message translates to:
  /// **'Devices'**
  String get navDevices;

  /// No description provided for @navSettings.
  ///
  /// In en, this message translates to:
  /// **'Settings'**
  String get navSettings;

  /// No description provided for @lastSeen.
  ///
  /// In en, this message translates to:
  /// **'Last seen {ago}'**
  String lastSeen(String ago);

  /// No description provided for @today.
  ///
  /// In en, this message translates to:
  /// **'Today'**
  String get today;

  /// No description provided for @yesterday.
  ///
  /// In en, this message translates to:
  /// **'Yesterday'**
  String get yesterday;

  /// No description provided for @agoJustNow.
  ///
  /// In en, this message translates to:
  /// **'just now'**
  String get agoJustNow;

  /// No description provided for @agoMinutes.
  ///
  /// In en, this message translates to:
  /// **'{n, plural, =1{1 minute ago} other{{n} minutes ago}}'**
  String agoMinutes(int n);

  /// No description provided for @agoHours.
  ///
  /// In en, this message translates to:
  /// **'{n, plural, =1{1 hour ago} other{{n} hours ago}}'**
  String agoHours(int n);

  /// No description provided for @agoDays.
  ///
  /// In en, this message translates to:
  /// **'{n, plural, =1{1 day ago} other{{n} days ago}}'**
  String agoDays(int n);

  /// No description provided for @remainingSeconds.
  ///
  /// In en, this message translates to:
  /// **'{n} s left'**
  String remainingSeconds(int n);

  /// No description provided for @remainingMinutes.
  ///
  /// In en, this message translates to:
  /// **'{n} min left'**
  String remainingMinutes(int n);

  /// No description provided for @remainingHours.
  ///
  /// In en, this message translates to:
  /// **'{n} h left'**
  String remainingHours(int n);

  /// No description provided for @thisDevice.
  ///
  /// In en, this message translates to:
  /// **'This device'**
  String get thisDevice;

  /// No description provided for @removedDevice.
  ///
  /// In en, this message translates to:
  /// **'Removed device'**
  String get removedDevice;

  /// No description provided for @otherDevices.
  ///
  /// In en, this message translates to:
  /// **'{count, plural, =0{Other devices} other{Other devices ({count})}}'**
  String otherDevices(int count);

  /// No description provided for @cancel.
  ///
  /// In en, this message translates to:
  /// **'Cancel'**
  String get cancel;

  /// No description provided for @close.
  ///
  /// In en, this message translates to:
  /// **'Close'**
  String get close;

  /// No description provided for @save.
  ///
  /// In en, this message translates to:
  /// **'Save'**
  String get save;

  /// No description provided for @change.
  ///
  /// In en, this message translates to:
  /// **'Change'**
  String get change;

  /// No description provided for @copy.
  ///
  /// In en, this message translates to:
  /// **'Copy'**
  String get copy;

  /// No description provided for @copied.
  ///
  /// In en, this message translates to:
  /// **'Copied'**
  String get copied;

  /// No description provided for @delete.
  ///
  /// In en, this message translates to:
  /// **'Delete'**
  String get delete;

  /// No description provided for @startFailed.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam couldn’t start.'**
  String get startFailed;

  /// No description provided for @uploadCount.
  ///
  /// In en, this message translates to:
  /// **'Sending {count, plural, =1{1 file} other{{count} files}}'**
  String uploadCount(int count);

  /// No description provided for @preparingSend.
  ///
  /// In en, this message translates to:
  /// **'Preparing to send {done} of {total} · {percent}%'**
  String preparingSend(int done, int total, int percent);

  /// No description provided for @preparingSendOne.
  ///
  /// In en, this message translates to:
  /// **'Preparing to send · {percent}%'**
  String preparingSendOne(int percent);

  /// No description provided for @preparingTitle.
  ///
  /// In en, this message translates to:
  /// **'Preparing to send'**
  String get preparingTitle;

  /// No description provided for @startFailedStorage.
  ///
  /// In en, this message translates to:
  /// **'The data saved on this device is damaged or can’t be read by this version of FerryBeam, so it can’t be opened.'**
  String get startFailedStorage;

  /// No description provided for @startFailedKeychain.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam couldn’t get the key that protects this device’s identity from this Mac’s keychain. Make sure you’re signed in to this Mac and it’s unlocked, then open FerryBeam again.'**
  String get startFailedKeychain;

  /// No description provided for @startFailedIdentityKey.
  ///
  /// In en, this message translates to:
  /// **'This device’s identity doesn’t match the key saved in this Mac’s keychain, so FerryBeam can’t open it. This can happen after the Mac’s keychain is reset. You can start over on this Mac as a new device.'**
  String get startFailedIdentityKey;

  /// No description provided for @startFailedKeychainPhone.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam couldn’t get the key that protects this device’s identity from this iPhone’s keychain. If the iPhone was just restarted, unlock it once, then open FerryBeam again.'**
  String get startFailedKeychainPhone;

  /// No description provided for @startFailedIdentityKeyPhone.
  ///
  /// In en, this message translates to:
  /// **'This device’s identity doesn’t match the key saved in this iPhone’s keychain, so FerryBeam can’t open it. This can happen after moving to a new iPhone or restoring from a backup. You can start over on this iPhone as a new device.'**
  String get startFailedIdentityKeyPhone;

  /// No description provided for @resetData.
  ///
  /// In en, this message translates to:
  /// **'Clear this device’s data and start over'**
  String get resetData;

  /// No description provided for @resetDataTitle.
  ///
  /// In en, this message translates to:
  /// **'Clear this device’s data?'**
  String get resetDataTitle;

  /// No description provided for @resetDataBody.
  ///
  /// In en, this message translates to:
  /// **'Everything FerryBeam keeps on this device will be deleted: history, settings, and received files. This can’t be undone. Files you saved elsewhere aren’t affected. You’ll need to pair this device with your other devices again.'**
  String get resetDataBody;

  /// No description provided for @resetAsNewDevice.
  ///
  /// In en, this message translates to:
  /// **'Clear this computer’s data and start over as a new device'**
  String get resetAsNewDevice;

  /// No description provided for @resetAsNewDevicePhone.
  ///
  /// In en, this message translates to:
  /// **'Clear this iPhone’s data and start over as a new device'**
  String get resetAsNewDevicePhone;

  /// No description provided for @resetAsNewDeviceTitle.
  ///
  /// In en, this message translates to:
  /// **'Start over as a new device?'**
  String get resetAsNewDeviceTitle;

  /// No description provided for @resetAsNewDeviceBody.
  ///
  /// In en, this message translates to:
  /// **'Everything FerryBeam keeps on this device will be deleted: history, settings, and received files. This can’t be undone. Files you saved elsewhere aren’t affected. You’ll need to pair this device with your other devices again. It’s best to first remove this device from the device list on one of your other devices.'**
  String get resetAsNewDeviceBody;

  /// No description provided for @resetAsNewDeviceConfirm.
  ///
  /// In en, this message translates to:
  /// **'Clear and start over'**
  String get resetAsNewDeviceConfirm;

  /// No description provided for @clear.
  ///
  /// In en, this message translates to:
  /// **'Clear'**
  String get clear;

  /// No description provided for @relayOfficial.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam relay'**
  String get relayOfficial;

  /// No description provided for @relayIroh.
  ///
  /// In en, this message translates to:
  /// **'iroh public relays'**
  String get relayIroh;

  /// No description provided for @relayIrohBody.
  ///
  /// In en, this message translates to:
  /// **'Free relays provided by the makers of iroh, the networking library FerryBeam uses. Speed is limited and availability isn’t guaranteed. Suitable for trying FerryBeam.'**
  String get relayIrohBody;

  /// No description provided for @relayCustom.
  ///
  /// In en, this message translates to:
  /// **'Your own relay'**
  String get relayCustom;

  /// No description provided for @relayCustomBody.
  ///
  /// In en, this message translates to:
  /// **'A relay server you run yourself.'**
  String get relayCustomBody;

  /// No description provided for @relayCustomUse.
  ///
  /// In en, this message translates to:
  /// **'Use this address'**
  String get relayCustomUse;

  /// No description provided for @relayCustomTest.
  ///
  /// In en, this message translates to:
  /// **'Test connection'**
  String get relayCustomTest;

  /// No description provided for @relayUrlEmpty.
  ///
  /// In en, this message translates to:
  /// **'Enter the address of your relay server.'**
  String get relayUrlEmpty;

  /// No description provided for @relayUrlNotHttps.
  ///
  /// In en, this message translates to:
  /// **'The address must start with https://, for example https://relay.example.com'**
  String get relayUrlNotHttps;

  /// No description provided for @relayUrlInvalid.
  ///
  /// In en, this message translates to:
  /// **'This isn’t a valid web address.'**
  String get relayUrlInvalid;

  /// No description provided for @relayUrlHasQuery.
  ///
  /// In en, this message translates to:
  /// **'Remove ? or # and everything after it.'**
  String get relayUrlHasQuery;

  /// No description provided for @relayTesting.
  ///
  /// In en, this message translates to:
  /// **'Testing…'**
  String get relayTesting;

  /// No description provided for @relayTestOk.
  ///
  /// In en, this message translates to:
  /// **'Connected. Responded in {ms} ms.'**
  String relayTestOk(int ms);

  /// No description provided for @relayTestNotFound.
  ///
  /// In en, this message translates to:
  /// **'This domain name can’t be found.'**
  String get relayTestNotFound;

  /// No description provided for @relayTestTimeout.
  ///
  /// In en, this message translates to:
  /// **'No response within 6 seconds.'**
  String get relayTestTimeout;

  /// No description provided for @relayTestCertificate.
  ///
  /// In en, this message translates to:
  /// **'The certificate isn’t valid, so a secure connection can’t be established.'**
  String get relayTestCertificate;

  /// No description provided for @relayTestStatus.
  ///
  /// In en, this message translates to:
  /// **'The server responded ({status}), but it doesn’t appear to be a relay.'**
  String relayTestStatus(int status);

  /// No description provided for @relayTestUnreachable.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t reach this server.'**
  String get relayTestUnreachable;

  /// No description provided for @relaySwitchNote.
  ///
  /// In en, this message translates to:
  /// **'Switching interrupts all connections for a few seconds. They reconnect automatically.'**
  String get relaySwitchNote;

  /// No description provided for @relaySwitchTitle.
  ///
  /// In en, this message translates to:
  /// **'Switch relay now?'**
  String get relaySwitchTitle;

  /// No description provided for @relaySwitchBusy.
  ///
  /// In en, this message translates to:
  /// **'Files are being transferred. Switching interrupts the connections for a few seconds. Transfers pause, then resume where they stopped.'**
  String get relaySwitchBusy;

  /// No description provided for @relaySwitchConfirm.
  ///
  /// In en, this message translates to:
  /// **'Switch'**
  String get relaySwitchConfirm;

  /// No description provided for @errInsufficientSpace.
  ///
  /// In en, this message translates to:
  /// **'Not enough disk space. Free up space, then select Try again. The transfer resumes where it stopped.'**
  String get errInsufficientSpace;

  /// No description provided for @errTooLarge.
  ///
  /// In en, this message translates to:
  /// **'This file is larger than 64 GiB, the maximum size for a single file, and can’t be sent.'**
  String get errTooLarge;

  /// No description provided for @fileHashMismatch.
  ///
  /// In en, this message translates to:
  /// **'The received content didn’t match the original file and was discarded. You can try again.'**
  String get fileHashMismatch;

  /// No description provided for @changeSetting.
  ///
  /// In en, this message translates to:
  /// **'Change setting'**
  String get changeSetting;

  /// No description provided for @connectionCustom.
  ///
  /// In en, this message translates to:
  /// **'Custom'**
  String get connectionCustom;

  /// No description provided for @advancedSettings.
  ///
  /// In en, this message translates to:
  /// **'Advanced settings'**
  String get advancedSettings;

  /// No description provided for @advancedServer.
  ///
  /// In en, this message translates to:
  /// **'Connection server'**
  String get advancedServer;

  /// No description provided for @advancedServerIntro.
  ///
  /// In en, this message translates to:
  /// **'When two devices aren’t on the same network, they find each other and exchange data through this server (a relay). It only forwards encrypted data and can’t read it.'**
  String get advancedServerIntro;

  /// No description provided for @relayOfficialBody.
  ///
  /// In en, this message translates to:
  /// **'Operated by FerryBeam. Speed is limited. It only forwards encrypted data.'**
  String get relayOfficialBody;

  /// No description provided for @serverLanOnly.
  ///
  /// In en, this message translates to:
  /// **'None, local network only'**
  String get serverLanOnly;

  /// No description provided for @serverLanOnlyBody.
  ///
  /// In en, this message translates to:
  /// **'Doesn’t connect to any server. Only devices on the same Wi-Fi or local network, or nearby devices with Bluetooth on, can exchange data.'**
  String get serverLanOnlyBody;

  /// No description provided for @advancedSlowLine.
  ///
  /// In en, this message translates to:
  /// **'Files over a slow connection (relay or Bluetooth)'**
  String get advancedSlowLine;

  /// No description provided for @slowLineIntro.
  ///
  /// In en, this message translates to:
  /// **'When two devices can’t connect directly over a network, data goes through the relay or over Bluetooth, which is much slower. Text messages are small and can always be sent this way.'**
  String get slowLineIntro;

  /// No description provided for @slowAuto.
  ///
  /// In en, this message translates to:
  /// **'Automatic'**
  String get slowAuto;

  /// No description provided for @slowAutoBody.
  ///
  /// In en, this message translates to:
  /// **'Files up to {limit} are sent over a slow connection automatically. Larger files wait for a faster connection. Over Bluetooth, you can also send them right away. There’s no size limit on your own relay server.'**
  String slowAutoBody(String limit);

  /// No description provided for @slowAsk.
  ///
  /// In en, this message translates to:
  /// **'Ask each time'**
  String get slowAsk;

  /// No description provided for @slowAskBody.
  ///
  /// In en, this message translates to:
  /// **'You’re asked before a file larger than {size} is sent over a slow connection.'**
  String slowAskBody(String size);

  /// No description provided for @slowDirectOnly.
  ///
  /// In en, this message translates to:
  /// **'Never, direct connection only'**
  String get slowDirectOnly;

  /// No description provided for @slowDirectOnlyBody.
  ///
  /// In en, this message translates to:
  /// **'Files wait until the two devices can connect directly over a network, for example on the same Wi-Fi network. Bluetooth counts as a slow connection.'**
  String get slowDirectOnlyBody;

  /// No description provided for @slowLanOnly.
  ///
  /// In en, this message translates to:
  /// **'Can’t be changed when “None, local network only” is selected. Files over Bluetooth follow “Automatic”.'**
  String get slowLanOnly;

  /// No description provided for @diagTitle.
  ///
  /// In en, this message translates to:
  /// **'Connection diagnostics'**
  String get diagTitle;

  /// No description provided for @diagEntryHint.
  ///
  /// In en, this message translates to:
  /// **'The relay, the path to each device, and the network log.'**
  String get diagEntryHint;

  /// No description provided for @diagStatus.
  ///
  /// In en, this message translates to:
  /// **'Current status'**
  String get diagStatus;

  /// No description provided for @diagRelaySetting.
  ///
  /// In en, this message translates to:
  /// **'Relay setting'**
  String get diagRelaySetting;

  /// No description provided for @diagRelayUrl.
  ///
  /// In en, this message translates to:
  /// **'Relay URL'**
  String get diagRelayUrl;

  /// No description provided for @diagRelayConnection.
  ///
  /// In en, this message translates to:
  /// **'Relay connection'**
  String get diagRelayConnection;

  /// No description provided for @diagConnected.
  ///
  /// In en, this message translates to:
  /// **'Connected'**
  String get diagConnected;

  /// No description provided for @diagNotConnected.
  ///
  /// In en, this message translates to:
  /// **'Not connected'**
  String get diagNotConnected;

  /// No description provided for @diagDevices.
  ///
  /// In en, this message translates to:
  /// **'Devices'**
  String get diagDevices;

  /// No description provided for @diagNoDevices.
  ///
  /// In en, this message translates to:
  /// **'No other devices'**
  String get diagNoDevices;

  /// No description provided for @diagPeerOffline.
  ///
  /// In en, this message translates to:
  /// **'Offline'**
  String get diagPeerOffline;

  /// No description provided for @diagPeerDirect.
  ///
  /// In en, this message translates to:
  /// **'Direct'**
  String get diagPeerDirect;

  /// No description provided for @diagPeerRelay.
  ///
  /// In en, this message translates to:
  /// **'Relay'**
  String get diagPeerRelay;

  /// No description provided for @diagPeerBluetooth.
  ///
  /// In en, this message translates to:
  /// **'Bluetooth'**
  String get diagPeerBluetooth;

  /// No description provided for @diagLog.
  ///
  /// In en, this message translates to:
  /// **'Log (newest first)'**
  String get diagLog;

  /// No description provided for @diagCopyLog.
  ///
  /// In en, this message translates to:
  /// **'Copy log'**
  String get diagCopyLog;

  /// No description provided for @diagLogEmpty.
  ///
  /// In en, this message translates to:
  /// **'No log entries.'**
  String get diagLogEmpty;

  /// No description provided for @routeDirect.
  ///
  /// In en, this message translates to:
  /// **'Connected'**
  String get routeDirect;

  /// No description provided for @routeRelay.
  ///
  /// In en, this message translates to:
  /// **'Connected, slower'**
  String get routeRelay;

  /// No description provided for @routeBluetooth.
  ///
  /// In en, this message translates to:
  /// **'Connected, slower'**
  String get routeBluetooth;

  /// No description provided for @routeOffline.
  ///
  /// In en, this message translates to:
  /// **'Not connected'**
  String get routeOffline;

  /// No description provided for @routeDirectDetail.
  ///
  /// In en, this message translates to:
  /// **'Connected directly, at full speed.'**
  String get routeDirectDetail;

  /// No description provided for @routeRelayDetail.
  ///
  /// In en, this message translates to:
  /// **'Connected through a server, which is slower. Both devices on the same Wi-Fi is much faster.'**
  String get routeRelayDetail;

  /// No description provided for @routeBluetoothDetail.
  ///
  /// In en, this message translates to:
  /// **'Connected over Bluetooth because the device is nearby. This is slower. Both devices on the same Wi-Fi is much faster.'**
  String get routeBluetoothDetail;

  /// No description provided for @routeOfflineDetail.
  ///
  /// In en, this message translates to:
  /// **'Can’t connect right now. Make sure FerryBeam is open on it and it’s online, or nearby with Bluetooth on.'**
  String get routeOfflineDetail;

  /// No description provided for @useRelay.
  ///
  /// In en, this message translates to:
  /// **'Send now (slower)'**
  String get useRelay;

  /// No description provided for @waitForDirect.
  ///
  /// In en, this message translates to:
  /// **'Wait'**
  String get waitForDirect;

  /// No description provided for @fileSlowQuestion.
  ///
  /// In en, this message translates to:
  /// **'{device} can only be reached over a slow connection. This file is {size} and will take about {eta}. Send it now?'**
  String fileSlowQuestion(String device, String size, String eta);

  /// No description provided for @fileWaitingFaster.
  ///
  /// In en, this message translates to:
  /// **'Waiting for a faster connection. The transfer continues automatically.'**
  String get fileWaitingFaster;

  /// No description provided for @fileWaitingFasterSetting.
  ///
  /// In en, this message translates to:
  /// **'Waiting for a faster connection. Based on your settings, files are sent only when the two devices can connect directly over a network, for example on the same Wi-Fi network.'**
  String get fileWaitingFasterSetting;

  /// No description provided for @fileTooLargeForSlowLine.
  ///
  /// In en, this message translates to:
  /// **'This file is too large for the current connection. Connect both devices to the same Wi-Fi network and the transfer starts automatically.'**
  String get fileTooLargeForSlowLine;

  /// No description provided for @fileLargeWaitingFaster.
  ///
  /// In en, this message translates to:
  /// **'This file is large and is waiting for a faster connection. Connect both devices to the same Wi-Fi network and the transfer starts automatically.'**
  String get fileLargeWaitingFaster;

  /// No description provided for @fileSlowEta.
  ///
  /// In en, this message translates to:
  /// **'The connection is slow. About {eta} remaining. Connecting both devices to the same Wi-Fi network is much faster.'**
  String fileSlowEta(String eta);

  /// No description provided for @fileSlowLong.
  ///
  /// In en, this message translates to:
  /// **'The connection is slow, so this may take a long time. Connecting both devices to the same Wi-Fi network is much faster.'**
  String get fileSlowLong;

  /// No description provided for @etaUnderMinute.
  ///
  /// In en, this message translates to:
  /// **'less than a minute'**
  String get etaUnderMinute;

  /// No description provided for @etaMinutes.
  ///
  /// In en, this message translates to:
  /// **'{n, plural, =1{1 minute} other{{n} minutes}}'**
  String etaMinutes(int n);

  /// No description provided for @etaHours.
  ///
  /// In en, this message translates to:
  /// **'{n, plural, =1{1 hour} other{{n} hours}}'**
  String etaHours(int n);

  /// No description provided for @etaLong.
  ///
  /// In en, this message translates to:
  /// **'a long time'**
  String get etaLong;

  /// No description provided for @notifyRelayBody.
  ///
  /// In en, this message translates to:
  /// **'{name} ({size}) can only be transferred over a slow connection.'**
  String notifyRelayBody(Object name, Object size);

  /// No description provided for @pairInviteBody.
  ///
  /// In en, this message translates to:
  /// **'Open FerryBeam on your other device, select “Join another device”, then scan this code or copy the pairing code below to that device.'**
  String get pairInviteBody;

  /// No description provided for @pairCopyTicket.
  ///
  /// In en, this message translates to:
  /// **'Copy pairing code'**
  String get pairCopyTicket;

  /// No description provided for @pairTicketCopied.
  ///
  /// In en, this message translates to:
  /// **'Pairing code copied'**
  String get pairTicketCopied;

  /// No description provided for @pairTicketFailed.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t create a pairing code. Try again.'**
  String get pairTicketFailed;

  /// No description provided for @pairNewCode.
  ///
  /// In en, this message translates to:
  /// **'Show new code'**
  String get pairNewCode;

  /// No description provided for @pairJoinBody.
  ///
  /// In en, this message translates to:
  /// **'This device will be paired with the other device. Content already on this device stays on it.'**
  String get pairJoinBody;

  /// No description provided for @pairOrPaste.
  ///
  /// In en, this message translates to:
  /// **'Or paste the pairing code'**
  String get pairOrPaste;

  /// No description provided for @pairInvalidTicket.
  ///
  /// In en, this message translates to:
  /// **'This isn’t a FerryBeam pairing code. Copy it again from the other device.'**
  String get pairInvalidTicket;

  /// No description provided for @pairJoinFailed.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t connect to the other device. Make sure FerryBeam is open on it and the code is still on screen. Pairing works best when both devices are on the same Wi-Fi network, or close together with Bluetooth on.'**
  String get pairJoinFailed;

  /// No description provided for @pairRequestBody.
  ///
  /// In en, this message translates to:
  /// **'Allow only if you just scanned or pasted the pairing code on that device yourself.'**
  String get pairRequestBody;

  /// No description provided for @scanNoPermission.
  ///
  /// In en, this message translates to:
  /// **'Scanning requires camera access. Allow it in system settings, or paste the pairing code instead.'**
  String get scanNoPermission;

  /// No description provided for @scanUnavailable.
  ///
  /// In en, this message translates to:
  /// **'The camera isn’t available. Paste the pairing code instead.'**
  String get scanUnavailable;

  /// No description provided for @errDetails.
  ///
  /// In en, this message translates to:
  /// **'Details'**
  String get errDetails;

  /// No description provided for @errGeneric.
  ///
  /// In en, this message translates to:
  /// **'Something went wrong and the action wasn’t completed. Try again later.'**
  String get errGeneric;

  /// No description provided for @errInvalidArgument.
  ///
  /// In en, this message translates to:
  /// **'The action wasn’t completed because some content isn’t valid. Check it and try again.'**
  String get errInvalidArgument;

  /// No description provided for @errTicketExpired.
  ///
  /// In en, this message translates to:
  /// **'This pairing code has expired. Show a new code on the other device.'**
  String get errTicketExpired;

  /// No description provided for @errTicketRefused.
  ///
  /// In en, this message translates to:
  /// **'The other device didn’t accept this pairing code. It may already have been used. Show a new code and try again.'**
  String get errTicketRefused;

  /// No description provided for @errPairingRejected.
  ///
  /// In en, this message translates to:
  /// **'The other device declined the request to join.'**
  String get errPairingRejected;

  /// No description provided for @errPairingTimeout.
  ///
  /// In en, this message translates to:
  /// **'The other device didn’t respond. Select Allow on it, then try again.'**
  String get errPairingTimeout;

  /// No description provided for @errPairingInterrupted.
  ///
  /// In en, this message translates to:
  /// **'Pairing wasn’t completed because the connection was lost. Show a new code on the other device and try again.'**
  String get errPairingInterrupted;

  /// No description provided for @errAlreadyPaired.
  ///
  /// In en, this message translates to:
  /// **'This device is already paired with other devices, so it can’t join by scanning another device’s code. Instead, on this device select Add device > Invite from this device to show a pairing code, then scan it with the new device.'**
  String get errAlreadyPaired;

  /// No description provided for @errNotMember.
  ///
  /// In en, this message translates to:
  /// **'That device is no longer in your device list.'**
  String get errNotMember;

  /// No description provided for @errNotFound.
  ///
  /// In en, this message translates to:
  /// **'This item can’t be found. It may have been deleted.'**
  String get errNotFound;

  /// No description provided for @errInvalidState.
  ///
  /// In en, this message translates to:
  /// **'This action isn’t available right now. Try again later.'**
  String get errInvalidState;

  /// No description provided for @errAlreadyRunning.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam is already running. Close the other one first.'**
  String get errAlreadyRunning;

  /// No description provided for @errTooLargeGeneric.
  ///
  /// In en, this message translates to:
  /// **'This content is too large to send.'**
  String get errTooLargeGeneric;

  /// No description provided for @errSourceGone.
  ///
  /// In en, this message translates to:
  /// **'The original file was moved or deleted and can’t be sent.'**
  String get errSourceGone;

  /// No description provided for @errIdentity.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t read this device’s identity.'**
  String get errIdentity;

  /// No description provided for @errKeychainUnavailable.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t get the key that protects this device’s identity from the keychain.'**
  String get errKeychainUnavailable;

  /// No description provided for @errIdentityKeyMismatch.
  ///
  /// In en, this message translates to:
  /// **'This device’s identity doesn’t match the key saved in the keychain.'**
  String get errIdentityKeyMismatch;

  /// No description provided for @errStorage.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t read the data saved on this device.'**
  String get errStorage;

  /// No description provided for @errIo.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t read or write a file. Make sure there’s enough space and the save location is writable.'**
  String get errIo;

  /// No description provided for @errNetwork.
  ///
  /// In en, this message translates to:
  /// **'A network error occurred. Check your connection and try again.'**
  String get errNetwork;

  /// No description provided for @errProtocol.
  ///
  /// In en, this message translates to:
  /// **'The other device sent data this device can’t read. The two devices may be running different versions of FerryBeam. Update both to the latest version.'**
  String get errProtocol;

  /// No description provided for @errCrypto.
  ///
  /// In en, this message translates to:
  /// **'A received item couldn’t be verified and was ignored.'**
  String get errCrypto;

  /// No description provided for @errUnsupported.
  ///
  /// In en, this message translates to:
  /// **'This feature isn’t available yet.'**
  String get errUnsupported;

  /// No description provided for @errShutdown.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam is shutting down.'**
  String get errShutdown;

  /// No description provided for @errNoSource.
  ///
  /// In en, this message translates to:
  /// **'No device can provide this file right now. The download continues when the device that sent it is online.'**
  String get errNoSource;

  /// No description provided for @errMailboxFull.
  ///
  /// In en, this message translates to:
  /// **'One of your devices has been offline for a long time, and no more content can be held for it right now. It syncs automatically when it’s back online. No action is needed.'**
  String get errMailboxFull;

  /// No description provided for @errMailboxForbidden.
  ///
  /// In en, this message translates to:
  /// **'One of your devices can’t receive new content right now. It syncs automatically once it connects to this device. If it was removed, you can ignore this message.'**
  String get errMailboxForbidden;

  /// No description provided for @leavingBanner.
  ///
  /// In en, this message translates to:
  /// **'This device is being disconnected from your other devices. This completes once they’ve been notified. Until then, nothing new can be sent.'**
  String get leavingBanner;

  /// No description provided for @composerLeaving.
  ///
  /// In en, this message translates to:
  /// **'Disconnecting. Sending is unavailable.'**
  String get composerLeaving;

  /// No description provided for @removedBanner.
  ///
  /// In en, this message translates to:
  /// **'This device is no longer paired with your other devices. Content already on it is kept. To keep using it, add it again from one of your other devices.'**
  String get removedBanner;

  /// No description provided for @notRecognizedBanner.
  ///
  /// In en, this message translates to:
  /// **'Your other devices no longer recognize this device. To add it again, select Add device on one of your other devices.'**
  String get notRecognizedBanner;

  /// No description provided for @forkedBanner.
  ///
  /// In en, this message translates to:
  /// **'The records on {device} don’t match your other devices. For security, remove it and add it again.'**
  String forkedBanner(String device);

  /// No description provided for @forkedRemove.
  ///
  /// In en, this message translates to:
  /// **'Remove {device}'**
  String forkedRemove(String device);

  /// No description provided for @gotIt.
  ///
  /// In en, this message translates to:
  /// **'OK'**
  String get gotIt;

  /// No description provided for @removing.
  ///
  /// In en, this message translates to:
  /// **'Removing {device}…'**
  String removing(String device);

  /// No description provided for @removedDone.
  ///
  /// In en, this message translates to:
  /// **'{device} removed'**
  String removedDone(String device);

  /// No description provided for @pairJoinWaiting.
  ///
  /// In en, this message translates to:
  /// **'Connecting to the other device and waiting for confirmation. This can take up to a minute. Select Allow on the other device. If no prompt appears there, the two devices can’t connect. Connect both to the same Wi-Fi network, or bring them close together with Bluetooth on.'**
  String get pairJoinWaiting;

  /// No description provided for @pairNoNetwork.
  ///
  /// In en, this message translates to:
  /// **'This device isn’t connected to a network and can’t use Bluetooth, so it can’t reach the other device. Connect to Wi-Fi or mobile data. Or turn on Bluetooth, allow FerryBeam to use it, and bring both devices close together.'**
  String get pairNoNetwork;

  /// No description provided for @pairInviteNoNetwork.
  ///
  /// In en, this message translates to:
  /// **'This device isn’t connected to a network and can’t use Bluetooth, so other devices can’t connect with this code. Connect to Wi-Fi or mobile data and show a new code, or turn on Bluetooth and allow FerryBeam to use it.'**
  String get pairInviteNoNetwork;

  /// No description provided for @errRemoved.
  ///
  /// In en, this message translates to:
  /// **'This device is no longer paired with your other devices. Content already on it is kept. To keep using it, add it again.'**
  String get errRemoved;

  /// No description provided for @errNotRecognized.
  ///
  /// In en, this message translates to:
  /// **'Your other devices no longer recognize this device. Add it again.'**
  String get errNotRecognized;

  /// No description provided for @errMemberForked.
  ///
  /// In en, this message translates to:
  /// **'One device’s records don’t match the others. For security, remove it in Devices and add it again.'**
  String get errMemberForked;

  /// No description provided for @errLogRewound.
  ///
  /// In en, this message translates to:
  /// **'This device has fewer records than your other devices expect. It may have been restored from an old backup. To avoid errors, start over as a new device in Settings, then add it again.'**
  String get errLogRewound;

  /// No description provided for @errRemoveFailed.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t remove the device. Try again later.'**
  String get errRemoveFailed;

  /// No description provided for @retry.
  ///
  /// In en, this message translates to:
  /// **'Try again'**
  String get retry;

  /// No description provided for @view.
  ///
  /// In en, this message translates to:
  /// **'View'**
  String get view;

  /// No description provided for @moreActions.
  ///
  /// In en, this message translates to:
  /// **'More'**
  String get moreActions;

  /// No description provided for @attachFiles.
  ///
  /// In en, this message translates to:
  /// **'Send files'**
  String get attachFiles;

  /// No description provided for @pickPhotos.
  ///
  /// In en, this message translates to:
  /// **'Photos'**
  String get pickPhotos;

  /// No description provided for @pickFiles.
  ///
  /// In en, this message translates to:
  /// **'Files'**
  String get pickFiles;

  /// No description provided for @send.
  ///
  /// In en, this message translates to:
  /// **'Send'**
  String get send;

  /// No description provided for @removeAttachment.
  ///
  /// In en, this message translates to:
  /// **'Remove'**
  String get removeAttachment;

  /// No description provided for @sentText.
  ///
  /// In en, this message translates to:
  /// **'Sent'**
  String get sentText;

  /// No description provided for @sentFiles.
  ///
  /// In en, this message translates to:
  /// **'{count, plural, =1{1 file sent} other{{count} files sent}}'**
  String sentFiles(int count);

  /// No description provided for @dropToSend.
  ///
  /// In en, this message translates to:
  /// **'Drop to send'**
  String get dropToSend;

  /// No description provided for @loadingOlder.
  ///
  /// In en, this message translates to:
  /// **'Loading earlier messages'**
  String get loadingOlder;

  /// No description provided for @addDevice.
  ///
  /// In en, this message translates to:
  /// **'Add device'**
  String get addDevice;

  /// No description provided for @emptyAloneTitle.
  ///
  /// In en, this message translates to:
  /// **'Add a second device'**
  String get emptyAloneTitle;

  /// No description provided for @emptyAloneBody.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam transfers text and files between your own devices. At least two devices are required.'**
  String get emptyAloneBody;

  /// No description provided for @download.
  ///
  /// In en, this message translates to:
  /// **'Download'**
  String get download;

  /// No description provided for @resume.
  ///
  /// In en, this message translates to:
  /// **'Resume'**
  String get resume;

  /// No description provided for @filePartial.
  ///
  /// In en, this message translates to:
  /// **'{progress} downloaded'**
  String filePartial(String progress);

  /// No description provided for @fileWaitingFor.
  ///
  /// In en, this message translates to:
  /// **'Waiting for {device} to come online'**
  String fileWaitingFor(String device);

  /// No description provided for @fileSaved.
  ///
  /// In en, this message translates to:
  /// **'{size}, received'**
  String fileSaved(String size);

  /// No description provided for @fileSentFromHere.
  ///
  /// In en, this message translates to:
  /// **'{size}, sent from this device'**
  String fileSentFromHere(String size);

  /// No description provided for @fileSourceGone.
  ///
  /// In en, this message translates to:
  /// **'The original was moved or deleted on {device}'**
  String fileSourceGone(String device);

  /// No description provided for @fileFailed.
  ///
  /// In en, this message translates to:
  /// **'Download interrupted'**
  String get fileFailed;

  /// No description provided for @devicesEmpty.
  ///
  /// In en, this message translates to:
  /// **'This is your only device.'**
  String get devicesEmpty;

  /// No description provided for @devicesFootnote.
  ///
  /// In en, this message translates to:
  /// **'Messages are sent only to the devices you choose.'**
  String get devicesFootnote;

  /// No description provided for @deviceId.
  ///
  /// In en, this message translates to:
  /// **'Device ID'**
  String get deviceId;

  /// No description provided for @rename.
  ///
  /// In en, this message translates to:
  /// **'Rename'**
  String get rename;

  /// No description provided for @renameTitle.
  ///
  /// In en, this message translates to:
  /// **'Rename this device'**
  String get renameTitle;

  /// No description provided for @renameHint.
  ///
  /// In en, this message translates to:
  /// **'For example: Desk PC'**
  String get renameHint;

  /// No description provided for @remove.
  ///
  /// In en, this message translates to:
  /// **'Remove'**
  String get remove;

  /// No description provided for @removeTitle.
  ///
  /// In en, this message translates to:
  /// **'Remove {device}?'**
  String removeTitle(String device);

  /// No description provided for @removeBody.
  ///
  /// In en, this message translates to:
  /// **'It will no longer receive new content or sync with your other devices. Content already saved on it isn’t deleted. In rare cases, this device may need to be paired again afterward.'**
  String get removeBody;

  /// No description provided for @pairInviteTab.
  ///
  /// In en, this message translates to:
  /// **'Invite from this device'**
  String get pairInviteTab;

  /// No description provided for @pairJoinTab.
  ///
  /// In en, this message translates to:
  /// **'Join another device'**
  String get pairJoinTab;

  /// No description provided for @pairInviteFootnote.
  ///
  /// In en, this message translates to:
  /// **'You’ll be asked to confirm on this device before a new device joins.'**
  String get pairInviteFootnote;

  /// No description provided for @pairExpiresIn.
  ///
  /// In en, this message translates to:
  /// **'Valid for {time}'**
  String pairExpiresIn(String time);

  /// No description provided for @pairScan.
  ///
  /// In en, this message translates to:
  /// **'Scan code'**
  String get pairScan;

  /// No description provided for @pairJoin.
  ///
  /// In en, this message translates to:
  /// **'Join'**
  String get pairJoin;

  /// No description provided for @pairJoining.
  ///
  /// In en, this message translates to:
  /// **'Joining'**
  String get pairJoining;

  /// No description provided for @pairJoined.
  ///
  /// In en, this message translates to:
  /// **'Joined. Your devices are syncing.'**
  String get pairJoined;

  /// No description provided for @pairRequestTitle.
  ///
  /// In en, this message translates to:
  /// **'{device} wants to join'**
  String pairRequestTitle(String device);

  /// No description provided for @pairAccept.
  ///
  /// In en, this message translates to:
  /// **'Allow'**
  String get pairAccept;

  /// No description provided for @pairReject.
  ///
  /// In en, this message translates to:
  /// **'Decline'**
  String get pairReject;

  /// No description provided for @scanHint.
  ///
  /// In en, this message translates to:
  /// **'Point the camera at the code shown on your other device'**
  String get scanHint;

  /// No description provided for @settingsDownloadSection.
  ///
  /// In en, this message translates to:
  /// **'Receiving files'**
  String get settingsDownloadSection;

  /// No description provided for @settingsAutoDownload.
  ///
  /// In en, this message translates to:
  /// **'Download automatically'**
  String get settingsAutoDownload;

  /// No description provided for @settingsAutoDownloadHint.
  ///
  /// In en, this message translates to:
  /// **'Larger files download when you select Download.'**
  String get settingsAutoDownloadHint;

  /// No description provided for @autoDownloadNever.
  ///
  /// In en, this message translates to:
  /// **'Never'**
  String get autoDownloadNever;

  /// No description provided for @autoDownloadAlways.
  ///
  /// In en, this message translates to:
  /// **'Any size'**
  String get autoDownloadAlways;

  /// No description provided for @autoDownloadUpTo.
  ///
  /// In en, this message translates to:
  /// **'Up to {size}'**
  String autoDownloadUpTo(String size);

  /// No description provided for @settingsServerUrl.
  ///
  /// In en, this message translates to:
  /// **'Mailbox and push server'**
  String get settingsServerUrl;

  /// No description provided for @settingsServerUrlHint.
  ///
  /// In en, this message translates to:
  /// **'The address of your own ferrybeam-server. Leave empty to use the default server.'**
  String get settingsServerUrlHint;

  /// No description provided for @settingsDefault.
  ///
  /// In en, this message translates to:
  /// **'Default'**
  String get settingsDefault;

  /// No description provided for @settingsUseDefault.
  ///
  /// In en, this message translates to:
  /// **'Use default'**
  String get settingsUseDefault;

  /// No description provided for @settingsUrlInvalid.
  ///
  /// In en, this message translates to:
  /// **'Enter an address that starts with https://'**
  String get settingsUrlInvalid;

  /// No description provided for @settingsComputerSection.
  ///
  /// In en, this message translates to:
  /// **'This computer'**
  String get settingsComputerSection;

  /// No description provided for @settingsAutostart.
  ///
  /// In en, this message translates to:
  /// **'Start with Windows'**
  String get settingsAutostart;

  /// No description provided for @settingsAutostartHint.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam starts in the system tray and can receive without an open window.'**
  String get settingsAutostartHint;

  /// No description provided for @settingsAboutSection.
  ///
  /// In en, this message translates to:
  /// **'About'**
  String get settingsAboutSection;

  /// No description provided for @settingsVersion.
  ///
  /// In en, this message translates to:
  /// **'Version {version}'**
  String settingsVersion(String version);

  /// No description provided for @settingsLicenses.
  ///
  /// In en, this message translates to:
  /// **'Open-source licenses'**
  String get settingsLicenses;

  /// No description provided for @trayShow.
  ///
  /// In en, this message translates to:
  /// **'Open FerryBeam'**
  String get trayShow;

  /// No description provided for @trayQuit.
  ///
  /// In en, this message translates to:
  /// **'Quit'**
  String get trayQuit;

  /// No description provided for @notifyItems.
  ///
  /// In en, this message translates to:
  /// **'{count} new messages'**
  String notifyItems(int count);

  /// No description provided for @notifySaved.
  ///
  /// In en, this message translates to:
  /// **'File saved'**
  String get notifySaved;

  /// No description provided for @notifyRelayTitle.
  ///
  /// In en, this message translates to:
  /// **'A large file is waiting for your decision'**
  String get notifyRelayTitle;

  /// No description provided for @transferCount.
  ///
  /// In en, this message translates to:
  /// **'{count} files'**
  String transferCount(int count);

  /// No description provided for @transferWaiting.
  ///
  /// In en, this message translates to:
  /// **'Waiting for a connection'**
  String get transferWaiting;

  /// No description provided for @fileSaveAs.
  ///
  /// In en, this message translates to:
  /// **'Save as…'**
  String get fileSaveAs;

  /// No description provided for @fileSave.
  ///
  /// In en, this message translates to:
  /// **'Save'**
  String get fileSave;

  /// No description provided for @fileOpenWith.
  ///
  /// In en, this message translates to:
  /// **'Open with another app'**
  String get fileOpenWith;

  /// No description provided for @fileOpenFailed.
  ///
  /// In en, this message translates to:
  /// **'The file couldn’t be opened.'**
  String get fileOpenFailed;

  /// No description provided for @fileNoAppTitle.
  ///
  /// In en, this message translates to:
  /// **'Can’t open this file on this device'**
  String get fileNoAppTitle;

  /// No description provided for @fileNoAppBody.
  ///
  /// In en, this message translates to:
  /// **'No app on this device can display this type of file. Try opening it with another app, or save the file.'**
  String get fileNoAppBody;

  /// No description provided for @fileProgramTitle.
  ///
  /// In en, this message translates to:
  /// **'This file may be a program'**
  String get fileProgramTitle;

  /// No description provided for @fileProgramBody.
  ///
  /// In en, this message translates to:
  /// **'Opening it would run a program on your computer, so FerryBeam won’t open it. If you’re sure it’s safe, find it in its folder and open it yourself. Windows may ask you to confirm again.'**
  String get fileProgramBody;

  /// No description provided for @fileSavedDone.
  ///
  /// In en, this message translates to:
  /// **'Saved'**
  String get fileSavedDone;

  /// No description provided for @fileSavedToPhotos.
  ///
  /// In en, this message translates to:
  /// **'Saved to Photos'**
  String get fileSavedToPhotos;

  /// No description provided for @fileSaveFailed.
  ///
  /// In en, this message translates to:
  /// **'The file couldn’t be saved.'**
  String get fileSaveFailed;

  /// No description provided for @exportFreeSpace.
  ///
  /// In en, this message translates to:
  /// **'Saved. Delete this file from FerryBeam to free up {size}?'**
  String exportFreeSpace(String size);

  /// No description provided for @keepInFerryBeam.
  ///
  /// In en, this message translates to:
  /// **'Keep'**
  String get keepInFerryBeam;

  /// No description provided for @deleteFromFerryBeam.
  ///
  /// In en, this message translates to:
  /// **'Delete from FerryBeam'**
  String get deleteFromFerryBeam;

  /// No description provided for @fileRemovedLocal.
  ///
  /// In en, this message translates to:
  /// **'Deleted from FerryBeam'**
  String get fileRemovedLocal;

  /// No description provided for @fileRemoveFailed.
  ///
  /// In en, this message translates to:
  /// **'The file couldn’t be deleted. Try again later.'**
  String get fileRemoveFailed;

  /// No description provided for @imageCounter.
  ///
  /// In en, this message translates to:
  /// **'{index} of {count}'**
  String imageCounter(int index, int count);

  /// No description provided for @imagePrevious.
  ///
  /// In en, this message translates to:
  /// **'Previous'**
  String get imagePrevious;

  /// No description provided for @imageNext.
  ///
  /// In en, this message translates to:
  /// **'Next'**
  String get imageNext;

  /// No description provided for @imageUnreadable.
  ///
  /// In en, this message translates to:
  /// **'This image can’t be displayed here.'**
  String get imageUnreadable;

  /// No description provided for @imageOpenInSystem.
  ///
  /// In en, this message translates to:
  /// **'Open in system viewer'**
  String get imageOpenInSystem;

  /// No description provided for @share.
  ///
  /// In en, this message translates to:
  /// **'Share'**
  String get share;

  /// No description provided for @saveToPhotos.
  ///
  /// In en, this message translates to:
  /// **'Save to Photos'**
  String get saveToPhotos;

  /// No description provided for @imageCopy.
  ///
  /// In en, this message translates to:
  /// **'Copy image'**
  String get imageCopy;

  /// No description provided for @imageCopied.
  ///
  /// In en, this message translates to:
  /// **'Image copied'**
  String get imageCopied;

  /// No description provided for @imageCopyFailed.
  ///
  /// In en, this message translates to:
  /// **'This image couldn’t be copied.'**
  String get imageCopyFailed;

  /// No description provided for @settingsStorageSection.
  ///
  /// In en, this message translates to:
  /// **'Storage'**
  String get settingsStorageSection;

  /// No description provided for @storageUsed.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam is using {size}'**
  String storageUsed(String size);

  /// No description provided for @storageUnknown.
  ///
  /// In en, this message translates to:
  /// **'Can’t determine how much space FerryBeam is using.'**
  String get storageUnknown;

  /// No description provided for @storageFileCount.
  ///
  /// In en, this message translates to:
  /// **'{count, plural, =1{1 file} other{{count} files}}'**
  String storageFileCount(int count);

  /// No description provided for @storageDeviceFree.
  ///
  /// In en, this message translates to:
  /// **'{size} free on this device'**
  String storageDeviceFree(String size);

  /// No description provided for @storageExplain.
  ///
  /// In en, this message translates to:
  /// **'Received files are kept in FerryBeam. To keep a file elsewhere, select Save on it.'**
  String get storageExplain;

  /// No description provided for @storageExplainDesktop.
  ///
  /// In en, this message translates to:
  /// **'Received files are kept in FerryBeam. To keep a file elsewhere, select Save as on it, or drag it to the desktop or a folder.'**
  String get storageExplainDesktop;

  /// No description provided for @storageClearOld.
  ///
  /// In en, this message translates to:
  /// **'Clear files older than 30 days'**
  String get storageClearOld;

  /// No description provided for @storageClearSaved.
  ///
  /// In en, this message translates to:
  /// **'Clear all files you’ve already saved'**
  String get storageClearSaved;

  /// No description provided for @storageClearOldTitle.
  ///
  /// In en, this message translates to:
  /// **'Clear files older than 30 days?'**
  String get storageClearOldTitle;

  /// No description provided for @storageClearOldBody.
  ///
  /// In en, this message translates to:
  /// **'Files received more than 30 days ago will be deleted from FerryBeam on this device. Copies you saved elsewhere aren’t affected.'**
  String get storageClearOldBody;

  /// No description provided for @storageClearSavedTitle.
  ///
  /// In en, this message translates to:
  /// **'Clear all files you’ve already saved?'**
  String get storageClearSavedTitle;

  /// No description provided for @storageClearSavedBody.
  ///
  /// In en, this message translates to:
  /// **'Files you’ve already saved elsewhere will be deleted from FerryBeam on this device. The copies you saved aren’t affected.'**
  String get storageClearSavedBody;

  /// No description provided for @storageFrees.
  ///
  /// In en, this message translates to:
  /// **'This frees up {size}.'**
  String storageFrees(String size);

  /// No description provided for @storageClear.
  ///
  /// In en, this message translates to:
  /// **'Clear'**
  String get storageClear;

  /// No description provided for @storageCleared.
  ///
  /// In en, this message translates to:
  /// **'Freed up {size}'**
  String storageCleared(String size);

  /// No description provided for @storageNothing.
  ///
  /// In en, this message translates to:
  /// **'No files to clear.'**
  String get storageNothing;

  /// No description provided for @storageClearFailed.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t clear the files. Try again later.'**
  String get storageClearFailed;

  /// No description provided for @storageReminder.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam is using {size}. You can clear older files in Settings.'**
  String storageReminder(String size);

  /// No description provided for @storageReminderLowDisk.
  ///
  /// In en, this message translates to:
  /// **'This device is running low on space. You can clear files received by FerryBeam in Settings.'**
  String get storageReminderLowDisk;

  /// No description provided for @storageReminderAction.
  ///
  /// In en, this message translates to:
  /// **'Free up space'**
  String get storageReminderAction;

  /// No description provided for @relayDownNotice.
  ///
  /// In en, this message translates to:
  /// **'Can’t reach the server. You can only share with devices on the same Wi-Fi network, or nearby devices with Bluetooth on.'**
  String get relayDownNotice;

  /// No description provided for @relayDownAction.
  ///
  /// In en, this message translates to:
  /// **'Check settings'**
  String get relayDownAction;

  /// No description provided for @showInFolder.
  ///
  /// In en, this message translates to:
  /// **'Show in folder'**
  String get showInFolder;

  /// No description provided for @settingsAutostartMac.
  ///
  /// In en, this message translates to:
  /// **'Open at login'**
  String get settingsAutostartMac;

  /// No description provided for @settingsAutostartHintMac.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam starts in the menu bar and can receive without an open window.'**
  String get settingsAutostartHintMac;

  /// No description provided for @menuSettings.
  ///
  /// In en, this message translates to:
  /// **'Settings…'**
  String get menuSettings;

  /// No description provided for @menuFile.
  ///
  /// In en, this message translates to:
  /// **'File'**
  String get menuFile;

  /// No description provided for @menuCloseWindow.
  ///
  /// In en, this message translates to:
  /// **'Close Window'**
  String get menuCloseWindow;

  /// No description provided for @timelineOnline.
  ///
  /// In en, this message translates to:
  /// **'{count, plural, =1{1 device online} other{{count} devices online}}'**
  String timelineOnline(int count);

  /// No description provided for @timelineAllOffline.
  ///
  /// In en, this message translates to:
  /// **'Your other devices are offline'**
  String get timelineAllOffline;

  /// No description provided for @timelineNoDevices.
  ///
  /// In en, this message translates to:
  /// **'No other devices'**
  String get timelineNoDevices;

  /// No description provided for @newEntries.
  ///
  /// In en, this message translates to:
  /// **'{count, plural, =1{1 new message} other{{count} new messages}}'**
  String newEntries(int count);

  /// No description provided for @jumpToLatest.
  ///
  /// In en, this message translates to:
  /// **'Back to latest'**
  String get jumpToLatest;

  /// No description provided for @picturesDelete.
  ///
  /// In en, this message translates to:
  /// **'Delete these {count} images'**
  String picturesDelete(int count);

  /// No description provided for @platformWindows.
  ///
  /// In en, this message translates to:
  /// **'Windows PC'**
  String get platformWindows;

  /// No description provided for @platformMac.
  ///
  /// In en, this message translates to:
  /// **'Mac'**
  String get platformMac;

  /// No description provided for @platformLinux.
  ///
  /// In en, this message translates to:
  /// **'Linux computer'**
  String get platformLinux;

  /// No description provided for @platformAndroid.
  ///
  /// In en, this message translates to:
  /// **'Android phone or tablet'**
  String get platformAndroid;

  /// No description provided for @platformIphone.
  ///
  /// In en, this message translates to:
  /// **'iPhone or iPad'**
  String get platformIphone;

  /// No description provided for @platformCli.
  ///
  /// In en, this message translates to:
  /// **'Command-line program'**
  String get platformCli;

  /// No description provided for @detailStatus.
  ///
  /// In en, this message translates to:
  /// **'Connection'**
  String get detailStatus;

  /// No description provided for @detailLastSeen.
  ///
  /// In en, this message translates to:
  /// **'Last seen'**
  String get detailLastSeen;

  /// No description provided for @removeDevice.
  ///
  /// In en, this message translates to:
  /// **'Remove this device'**
  String get removeDevice;

  /// No description provided for @showAll.
  ///
  /// In en, this message translates to:
  /// **'Show all'**
  String get showAll;

  /// No description provided for @fullText.
  ///
  /// In en, this message translates to:
  /// **'Full text'**
  String get fullText;

  /// No description provided for @fileSendingTo.
  ///
  /// In en, this message translates to:
  /// **'Sending to {device}'**
  String fileSendingTo(String device);

  /// No description provided for @listSeparator.
  ///
  /// In en, this message translates to:
  /// **', '**
  String get listSeparator;

  /// No description provided for @done.
  ///
  /// In en, this message translates to:
  /// **'Done'**
  String get done;

  /// No description provided for @navMessages.
  ///
  /// In en, this message translates to:
  /// **'Messages'**
  String get navMessages;

  /// No description provided for @allDevices.
  ///
  /// In en, this message translates to:
  /// **'All Devices'**
  String get allDevices;

  /// No description provided for @allDevicesHint.
  ///
  /// In en, this message translates to:
  /// **'Send to all your devices at once'**
  String get allDevicesHint;

  /// No description provided for @conversationNoMessages.
  ///
  /// In en, this message translates to:
  /// **'No messages yet'**
  String get conversationNoMessages;

  /// No description provided for @conversationRemoved.
  ///
  /// In en, this message translates to:
  /// **'Removed'**
  String get conversationRemoved;

  /// No description provided for @summaryFrom.
  ///
  /// In en, this message translates to:
  /// **'{device}: {text}'**
  String summaryFrom(String device, String text);

  /// No description provided for @summaryPicture.
  ///
  /// In en, this message translates to:
  /// **'Image'**
  String get summaryPicture;

  /// No description provided for @composerHintTo.
  ///
  /// In en, this message translates to:
  /// **'Message {device}'**
  String composerHintTo(String device);

  /// No description provided for @composerHintAll.
  ///
  /// In en, this message translates to:
  /// **'Send to all your devices'**
  String get composerHintAll;

  /// No description provided for @composerAlone.
  ///
  /// In en, this message translates to:
  /// **'Add a device to start sending'**
  String get composerAlone;

  /// No description provided for @composerReadOnly.
  ///
  /// In en, this message translates to:
  /// **'{device} is no longer one of your devices, so nothing can be sent to it. Existing content can still be viewed and deleted.'**
  String composerReadOnly(String device);

  /// No description provided for @headerRemoved.
  ///
  /// In en, this message translates to:
  /// **'No longer one of your devices'**
  String get headerRemoved;

  /// No description provided for @conversationEmptyTitle.
  ///
  /// In en, this message translates to:
  /// **'No messages here yet'**
  String get conversationEmptyTitle;

  /// No description provided for @conversationEmptyDevice.
  ///
  /// In en, this message translates to:
  /// **'Text and files you send here go only to {device}.'**
  String conversationEmptyDevice(String device);

  /// No description provided for @conversationEmptyAll.
  ///
  /// In en, this message translates to:
  /// **'Text and files you send here go to all your devices at once.'**
  String get conversationEmptyAll;

  /// No description provided for @deliveryWaiting.
  ///
  /// In en, this message translates to:
  /// **'Waiting for it to come online'**
  String get deliveryWaiting;

  /// No description provided for @deliverySent.
  ///
  /// In en, this message translates to:
  /// **'Sent'**
  String get deliverySent;

  /// No description provided for @deliveryDelivered.
  ///
  /// In en, this message translates to:
  /// **'Delivered'**
  String get deliveryDelivered;

  /// No description provided for @deliveryExpired.
  ///
  /// In en, this message translates to:
  /// **'Not delivered'**
  String get deliveryExpired;

  /// No description provided for @deliveryRefused.
  ///
  /// In en, this message translates to:
  /// **'Couldn’t be sent'**
  String get deliveryRefused;

  /// No description provided for @deliveryCancelled.
  ///
  /// In en, this message translates to:
  /// **'Canceled'**
  String get deliveryCancelled;

  /// No description provided for @deliveryCount.
  ///
  /// In en, this message translates to:
  /// **'Delivered {done}/{total}'**
  String deliveryCount(int done, int total);

  /// No description provided for @deliveryCountFailed.
  ///
  /// In en, this message translates to:
  /// **'{count} not delivered'**
  String deliveryCountFailed(int count);

  /// No description provided for @deliveryDetailsTitle.
  ///
  /// In en, this message translates to:
  /// **'Delivery status'**
  String get deliveryDetailsTitle;

  /// No description provided for @deleteEverywhere.
  ///
  /// In en, this message translates to:
  /// **'Delete from all devices'**
  String get deleteEverywhere;

  /// No description provided for @deleteEverywhereTitle.
  ///
  /// In en, this message translates to:
  /// **'Delete from all devices?'**
  String get deleteEverywhereTitle;

  /// No description provided for @deleteEverywhereBody.
  ///
  /// In en, this message translates to:
  /// **'It will be deleted from this device and from the devices that received it, along with the file kept in FerryBeam. Devices that haven’t received it yet won’t get it. Copies you saved elsewhere aren’t affected.'**
  String get deleteEverywhereBody;

  /// No description provided for @picturesDeleteEverywhere.
  ///
  /// In en, this message translates to:
  /// **'Delete these {count} images from all devices'**
  String picturesDeleteEverywhere(int count);

  /// No description provided for @picturesDeleteEverywhereTitle.
  ///
  /// In en, this message translates to:
  /// **'Delete these {count} images from all devices?'**
  String picturesDeleteEverywhereTitle(int count);

  /// No description provided for @picturesDeleteEverywhereBody.
  ///
  /// In en, this message translates to:
  /// **'They will be deleted from this device and from the devices that received them, along with the files kept in FerryBeam. Copies you saved elsewhere aren’t affected.'**
  String get picturesDeleteEverywhereBody;

  /// No description provided for @targetTitle.
  ///
  /// In en, this message translates to:
  /// **'Send to which device?'**
  String get targetTitle;

  /// No description provided for @targetOne.
  ///
  /// In en, this message translates to:
  /// **'Send to {device}?'**
  String targetOne(String device);

  /// No description provided for @targetAllBody.
  ///
  /// In en, this message translates to:
  /// **'{count} devices at once'**
  String targetAllBody(int count);

  /// No description provided for @dropToSendHintTo.
  ///
  /// In en, this message translates to:
  /// **'Files will be sent to {device}'**
  String dropToSendHintTo(String device);

  /// No description provided for @dropToSendHintChoose.
  ///
  /// In en, this message translates to:
  /// **'Choose a device after dropping'**
  String get dropToSendHintChoose;

  /// No description provided for @noOtherDevice.
  ///
  /// In en, this message translates to:
  /// **'No other devices yet. Add a device, then send.'**
  String get noOtherDevice;

  /// No description provided for @sendMessage.
  ///
  /// In en, this message translates to:
  /// **'Send message'**
  String get sendMessage;

  /// No description provided for @unreadCount.
  ///
  /// In en, this message translates to:
  /// **'{count} unread'**
  String unreadCount(int count);

  /// No description provided for @fileSourcesLeft.
  ///
  /// In en, this message translates to:
  /// **'{device} is no longer one of your devices, so this file can’t be downloaded.'**
  String fileSourcesLeft(String device);
}

class _L10nDelegate extends LocalizationsDelegate<L10n> {
  const _L10nDelegate();

  @override
  Future<L10n> load(Locale locale) {
    return SynchronousFuture<L10n>(lookupL10n(locale));
  }

  @override
  bool isSupported(Locale locale) =>
      <String>['en', 'zh'].contains(locale.languageCode);

  @override
  bool shouldReload(_L10nDelegate old) => false;
}

L10n lookupL10n(Locale locale) {
  // Lookup logic when only language code is specified.
  switch (locale.languageCode) {
    case 'en':
      return L10nEn();
    case 'zh':
      return L10nZh();
  }

  throw FlutterError(
    'L10n.delegate failed to load unsupported locale "$locale". This is likely '
    'an issue with the localizations generation tool. Please file an issue '
    'on GitHub with a reproducible sample app and the gen-l10n configuration '
    'that was used.',
  );
}
