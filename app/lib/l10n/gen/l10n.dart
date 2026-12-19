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

  /// No description provided for @navTimeline.
  ///
  /// In en, this message translates to:
  /// **'Timeline'**
  String get navTimeline;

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

  /// No description provided for @routeDirect.
  ///
  /// In en, this message translates to:
  /// **'Direct'**
  String get routeDirect;

  /// No description provided for @routeRelay.
  ///
  /// In en, this message translates to:
  /// **'Relay'**
  String get routeRelay;

  /// No description provided for @routeOffline.
  ///
  /// In en, this message translates to:
  /// **'Offline'**
  String get routeOffline;

  /// No description provided for @routeDirectDetail.
  ///
  /// In en, this message translates to:
  /// **'Connected device to device'**
  String get routeDirectDetail;

  /// No description provided for @routeRelayDetail.
  ///
  /// In en, this message translates to:
  /// **'Connected through the relay, speed limited'**
  String get routeRelayDetail;

  /// No description provided for @routeOfflineDetail.
  ///
  /// In en, this message translates to:
  /// **'Not reachable right now'**
  String get routeOfflineDetail;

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
  /// **'FerryBeam could not start.'**
  String get startFailed;

  /// No description provided for @uploadCount.
  ///
  /// In en, this message translates to:
  /// **'Sending {count, plural, =1{1 file} other{{count} files}}'**
  String uploadCount(int count);

  /// No description provided for @errPairingInterrupted.
  ///
  /// In en, this message translates to:
  /// **'The connection dropped before pairing finished. Make a new code and try again.'**
  String get errPairingInterrupted;

  /// No description provided for @errMailboxFull.
  ///
  /// In en, this message translates to:
  /// **'A device has been offline for a long time and its server mailbox is full. It will catch up when it is back online.'**
  String get errMailboxFull;

  /// No description provided for @errMailboxForbidden.
  ///
  /// In en, this message translates to:
  /// **'The server would not deliver to a device. It may have been removed or not be set up yet; it will catch up over a direct connection.'**
  String get errMailboxForbidden;

  /// No description provided for @shareConfirmTitle.
  ///
  /// In en, this message translates to:
  /// **'Send to all your devices?'**
  String get shareConfirmTitle;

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
  /// **'The data saved on this device is from an older, incompatible version of FerryBeam, or it is damaged, so it cannot be opened.'**
  String get startFailedStorage;

  /// No description provided for @resetData.
  ///
  /// In en, this message translates to:
  /// **'Clear this device\'s data and start over'**
  String get resetData;

  /// No description provided for @resetDataTitle.
  ///
  /// In en, this message translates to:
  /// **'Clear this device\'s data?'**
  String get resetDataTitle;

  /// No description provided for @resetDataBody.
  ///
  /// In en, this message translates to:
  /// **'This removes this device\'s identity, timeline and settings. You will pair it with your other devices again. Files you already downloaded are not touched.'**
  String get resetDataBody;

  /// No description provided for @clear.
  ///
  /// In en, this message translates to:
  /// **'Clear'**
  String get clear;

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

  /// No description provided for @composerHint.
  ///
  /// In en, this message translates to:
  /// **'Send to your devices'**
  String get composerHint;

  /// No description provided for @composerHintDesktop.
  ///
  /// In en, this message translates to:
  /// **'Send to your devices. Enter sends, Shift+Enter adds a line'**
  String get composerHintDesktop;

  /// No description provided for @attachFiles.
  ///
  /// In en, this message translates to:
  /// **'Send files'**
  String get attachFiles;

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

  /// No description provided for @dropToSendHint.
  ///
  /// In en, this message translates to:
  /// **'The files go to all your devices'**
  String get dropToSendHint;

  /// No description provided for @loadingOlder.
  ///
  /// In en, this message translates to:
  /// **'Loading earlier entries'**
  String get loadingOlder;

  /// No description provided for @noOtherDevices.
  ///
  /// In en, this message translates to:
  /// **'No other devices yet. Add one to start sending.'**
  String get noOtherDevices;

  /// No description provided for @addDevice.
  ///
  /// In en, this message translates to:
  /// **'Add a device'**
  String get addDevice;

  /// No description provided for @emptyTitle.
  ///
  /// In en, this message translates to:
  /// **'Nothing here yet'**
  String get emptyTitle;

  /// No description provided for @emptyBody.
  ///
  /// In en, this message translates to:
  /// **'Text and files you send from any of your devices show up here, on all of them.'**
  String get emptyBody;

  /// No description provided for @emptyAloneTitle.
  ///
  /// In en, this message translates to:
  /// **'Add your second device'**
  String get emptyAloneTitle;

  /// No description provided for @emptyAloneBody.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam moves text and files between your own devices. It needs at least two.'**
  String get emptyAloneBody;

  /// No description provided for @deleteTitle.
  ///
  /// In en, this message translates to:
  /// **'Delete this entry?'**
  String get deleteTitle;

  /// No description provided for @deleteBody.
  ///
  /// In en, this message translates to:
  /// **'It disappears from the timeline on all your devices. Files already saved stay where they are.'**
  String get deleteBody;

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

  /// No description provided for @useRelay.
  ///
  /// In en, this message translates to:
  /// **'Use the relay'**
  String get useRelay;

  /// No description provided for @waitForDirect.
  ///
  /// In en, this message translates to:
  /// **'Wait for direct'**
  String get waitForDirect;

  /// No description provided for @showInFolder.
  ///
  /// In en, this message translates to:
  /// **'Show in folder'**
  String get showInFolder;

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

  /// No description provided for @fileRelayQuestion.
  ///
  /// In en, this message translates to:
  /// **'{device} is only reachable through the relay, which is speed limited. This file is {size}.'**
  String fileRelayQuestion(String device, String size);

  /// No description provided for @fileWaitingDirect.
  ///
  /// In en, this message translates to:
  /// **'Paused until {device} is reachable directly'**
  String fileWaitingDirect(String device);

  /// No description provided for @fileSaved.
  ///
  /// In en, this message translates to:
  /// **'{size}, saved'**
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
  /// **'The download stopped'**
  String get fileFailed;

  /// No description provided for @devicesEmpty.
  ///
  /// In en, this message translates to:
  /// **'Only this device so far.'**
  String get devicesEmpty;

  /// No description provided for @devicesFootnote.
  ///
  /// In en, this message translates to:
  /// **'Everything you send goes to every device listed here, and to no one else.'**
  String get devicesFootnote;

  /// No description provided for @deviceId.
  ///
  /// In en, this message translates to:
  /// **'Device ID'**
  String get deviceId;

  /// No description provided for @copyId.
  ///
  /// In en, this message translates to:
  /// **'Copy device ID'**
  String get copyId;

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
  /// **'It stops receiving anything new and can no longer sync with your other devices. What it has already saved stays on it. In rare cases this device may need to be paired again afterwards.'**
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

  /// No description provided for @pairInviteBody.
  ///
  /// In en, this message translates to:
  /// **'Open FerryBeam on the new device, choose \"Join another device\", then scan this code or paste the ticket.'**
  String get pairInviteBody;

  /// No description provided for @pairInviteFootnote.
  ///
  /// In en, this message translates to:
  /// **'You will be asked to confirm here before the new device is let in.'**
  String get pairInviteFootnote;

  /// No description provided for @pairExpiresIn.
  ///
  /// In en, this message translates to:
  /// **'Valid for {time}'**
  String pairExpiresIn(String time);

  /// No description provided for @pairNewCode.
  ///
  /// In en, this message translates to:
  /// **'Show a new code'**
  String get pairNewCode;

  /// No description provided for @pairCopyTicket.
  ///
  /// In en, this message translates to:
  /// **'Copy ticket'**
  String get pairCopyTicket;

  /// No description provided for @pairTicketCopied.
  ///
  /// In en, this message translates to:
  /// **'Ticket copied'**
  String get pairTicketCopied;

  /// No description provided for @pairTicketFailed.
  ///
  /// In en, this message translates to:
  /// **'Could not create a pairing code.'**
  String get pairTicketFailed;

  /// No description provided for @pairJoinBody.
  ///
  /// In en, this message translates to:
  /// **'This device leaves the group it is in now and joins the other device\'s. Its timeline is kept and shared with the new group.'**
  String get pairJoinBody;

  /// No description provided for @pairScan.
  ///
  /// In en, this message translates to:
  /// **'Scan the code'**
  String get pairScan;

  /// No description provided for @pairOrPaste.
  ///
  /// In en, this message translates to:
  /// **'Or paste the ticket'**
  String get pairOrPaste;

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

  /// No description provided for @pairInvalidTicket.
  ///
  /// In en, this message translates to:
  /// **'This is not a FerryBeam ticket. Copy it again from the other device.'**
  String get pairInvalidTicket;

  /// No description provided for @pairJoinFailed.
  ///
  /// In en, this message translates to:
  /// **'Could not reach the other device. Check that its code is still on screen.'**
  String get pairJoinFailed;

  /// No description provided for @pairRequestTitle.
  ///
  /// In en, this message translates to:
  /// **'{device} wants to join'**
  String pairRequestTitle(String device);

  /// No description provided for @pairRequestBody.
  ///
  /// In en, this message translates to:
  /// **'Allow it only if you just scanned or pasted the code on that device yourself.'**
  String get pairRequestBody;

  /// No description provided for @pairAccept.
  ///
  /// In en, this message translates to:
  /// **'Allow'**
  String get pairAccept;

  /// No description provided for @pairReject.
  ///
  /// In en, this message translates to:
  /// **'Refuse'**
  String get pairReject;

  /// No description provided for @scanHint.
  ///
  /// In en, this message translates to:
  /// **'Point the camera at the code shown on your other device'**
  String get scanHint;

  /// No description provided for @scanNoPermission.
  ///
  /// In en, this message translates to:
  /// **'FerryBeam needs the camera to scan the code. Allow it in system settings, or paste the ticket instead.'**
  String get scanNoPermission;

  /// No description provided for @scanUnavailable.
  ///
  /// In en, this message translates to:
  /// **'The camera is not available. Paste the ticket instead.'**
  String get scanUnavailable;

  /// No description provided for @settingsRelaySection.
  ///
  /// In en, this message translates to:
  /// **'When a device is only reachable through the relay'**
  String get settingsRelaySection;

  /// No description provided for @policyStandard.
  ///
  /// In en, this message translates to:
  /// **'Ask for large files'**
  String get policyStandard;

  /// No description provided for @policyStandardBody.
  ///
  /// In en, this message translates to:
  /// **'Text and files under 20 MB go through the relay. Larger files pause and ask you first.'**
  String get policyStandardBody;

  /// No description provided for @policyDirectOnly.
  ///
  /// In en, this message translates to:
  /// **'Files only on a direct connection'**
  String get policyDirectOnly;

  /// No description provided for @policyDirectOnlyBody.
  ///
  /// In en, this message translates to:
  /// **'Text still syncs through the relay. Files wait until the devices reach each other directly.'**
  String get policyDirectOnlyBody;

  /// No description provided for @policyOffline.
  ///
  /// In en, this message translates to:
  /// **'No servers at all'**
  String get policyOffline;

  /// No description provided for @policyOfflineBody.
  ///
  /// In en, this message translates to:
  /// **'Nothing leaves your local network. Devices find each other only on the same Wi-Fi or hotspot.'**
  String get policyOfflineBody;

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
  /// **'Larger files wait until you tap Download.'**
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

  /// No description provided for @settingsDownloadDir.
  ///
  /// In en, this message translates to:
  /// **'Save files to'**
  String get settingsDownloadDir;

  /// No description provided for @settingsServerSection.
  ///
  /// In en, this message translates to:
  /// **'Servers'**
  String get settingsServerSection;

  /// No description provided for @settingsRelayUrl.
  ///
  /// In en, this message translates to:
  /// **'Relay'**
  String get settingsRelayUrl;

  /// No description provided for @settingsRelayUrlHint.
  ///
  /// In en, this message translates to:
  /// **'Address of your own iroh relay. Leave empty to use the default one.'**
  String get settingsRelayUrlHint;

  /// No description provided for @settingsServerUrl.
  ///
  /// In en, this message translates to:
  /// **'Mailbox and push server'**
  String get settingsServerUrl;

  /// No description provided for @settingsServerUrlHint.
  ///
  /// In en, this message translates to:
  /// **'Address of your own ferrybeam-server. Leave empty to use the default one.'**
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

  /// No description provided for @settingsServerUnused.
  ///
  /// In en, this message translates to:
  /// **'Not used while \"No servers at all\" is selected.'**
  String get settingsServerUnused;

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
  /// **'FerryBeam starts in the tray, so it can receive without a window open.'**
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

  /// No description provided for @settingsDiagnostics.
  ///
  /// In en, this message translates to:
  /// **'Connection self-check'**
  String get settingsDiagnostics;

  /// No description provided for @settingsDiagnosticsHint.
  ///
  /// In en, this message translates to:
  /// **'Starts the network layer and shows what it can reach.'**
  String get settingsDiagnosticsHint;

  /// No description provided for @settingsLicenses.
  ///
  /// In en, this message translates to:
  /// **'Open-source licences'**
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
  /// **'{count} new entries'**
  String notifyItems(int count);

  /// No description provided for @notifySaved.
  ///
  /// In en, this message translates to:
  /// **'File saved'**
  String get notifySaved;

  /// No description provided for @notifyRelayTitle.
  ///
  /// In en, this message translates to:
  /// **'A large file is waiting for your answer'**
  String get notifyRelayTitle;

  /// No description provided for @notifyRelayBody.
  ///
  /// In en, this message translates to:
  /// **'{name} ({size}) can only come through the relay right now.'**
  String notifyRelayBody(String name, String size);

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

  /// No description provided for @probeTitle.
  ///
  /// In en, this message translates to:
  /// **'Connection self-check'**
  String get probeTitle;

  /// No description provided for @probeRun.
  ///
  /// In en, this message translates to:
  /// **'Run again'**
  String get probeRun;

  /// No description provided for @probeRunning.
  ///
  /// In en, this message translates to:
  /// **'Starting the network layer'**
  String get probeRunning;

  /// No description provided for @probeEndpointId.
  ///
  /// In en, this message translates to:
  /// **'Endpoint ID'**
  String get probeEndpointId;

  /// No description provided for @probeRelay.
  ///
  /// In en, this message translates to:
  /// **'Relay'**
  String get probeRelay;

  /// No description provided for @probeRelayNone.
  ///
  /// In en, this message translates to:
  /// **'No relay connection'**
  String get probeRelayNone;

  /// No description provided for @probeDirectAddrs.
  ///
  /// In en, this message translates to:
  /// **'Direct addresses'**
  String get probeDirectAddrs;

  /// No description provided for @probeSockets.
  ///
  /// In en, this message translates to:
  /// **'Bound sockets'**
  String get probeSockets;

  /// No description provided for @probeElapsed.
  ///
  /// In en, this message translates to:
  /// **'Time to relay'**
  String get probeElapsed;

  /// No description provided for @probeStream.
  ///
  /// In en, this message translates to:
  /// **'Event stream from Rust'**
  String get probeStream;

  /// No description provided for @probeStreamWaiting.
  ///
  /// In en, this message translates to:
  /// **'Waiting for the first event'**
  String get probeStreamWaiting;

  /// No description provided for @probeStorage.
  ///
  /// In en, this message translates to:
  /// **'Download folder write test'**
  String get probeStorage;

  /// No description provided for @probeDiagnostics.
  ///
  /// In en, this message translates to:
  /// **'Warnings from the network layer'**
  String get probeDiagnostics;

  /// No description provided for @probeNone.
  ///
  /// In en, this message translates to:
  /// **'None'**
  String get probeNone;

  /// No description provided for @probeFailed.
  ///
  /// In en, this message translates to:
  /// **'The network layer did not start'**
  String get probeFailed;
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
