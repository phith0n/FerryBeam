# Changelog

All notable changes to FerryBeam are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## Unreleased

### New and improved

- Deleting a message from this device now asks first.
- You can now select several messages to delete or forward them together.
- "All Devices" is no longer pinned to the top of the conversation list; it is ordered with your devices by latest message.
- Press and hold a device in the list, or right-click it on a computer, to pin it to the top or remove it.
- Added FerryBeam Plus, which makes transfers between different networks faster.

### Fixed

- Fixed FerryBeam sometimes closing by itself on Android when one transfer started right after another ended.
- Adding a device over Bluetooth no longer fails when the two devices had been next to each other for a while.
- Entering a wrong pairing code a few times no longer blocks adding the device for ten minutes.
- A pairing code is no longer shown as expired when the clock of the device that scans it is ahead.

## 1.4.0 - 2026-12-25

### New and improved

- FerryBeam is now available in Japanese.
- FerryBeam is now available in Traditional Chinese.
- The Linux app now also runs on 64-bit ARM computers.
- iPhone and Android: added PNG support when photos are not sent as originals.
- iPhone and Android: improved the wording about size when sharing a photo.
- Improved the screen for choosing a device when sharing.
- Forward a message or a file to another of your devices.
- The Messages title no longer opens the Devices page when tapped.

### Fixed

- Fixed an issue on some iOS versions where a screenshot shared straight from the screenshot editor arrived as a file that could not be opened.
- Fixed FerryBeam closing by itself on Android 11 and earlier when sending or receiving files, and at startup on Android 7.
- Fixed devices staying on Bluetooth after the faster network connection was available again.
- Fixed a gray patch that appeared briefly on the Devices page after clicking a conversation's title.

## 1.3.1 - 2026-12-18

- If you leave FerryBeam open for days, it now tells you about a new version sooner: it also looks for one when you
  come back to it, not just once a day.
- Updated the part of FerryBeam that connects your devices. It brings security fixes and steadier connections
  when your devices reach each other through FerryBeam's servers.
- After a time without a network, for example in airplane mode, devices that had switched to Bluetooth now go back to
  the faster internet connection by themselves. Before, some stayed on Bluetooth.

## 1.3.0 - 2026-12-16

- On a computer, a copied picture, such as a screenshot or an image copied in a browser or chat app, can be pasted
  into the message box with Ctrl+V (⌘V on a Mac) and sent like a file.
- Files and photos now wait in the message box until you press Send, however you add them: with "+", by dragging
  them in, or by pasting. You can see what you are about to send (pictures show a small preview; tap or click it to
  see the picture large), remove something added by mistake, and type a message to go with it.
- Several pictures or messages that arrive together now bring one notification instead of one for each of them.
- When a new version is out, you can see what it brings: choose "What's new" next to "Update" or "Download".
- Some updates matter more than others, for example one that fixes a safety problem. FerryBeam now says when an
  update is important, keeps reminding you until you have it, and tells you even if you turned off "Check for
  updates automatically". In rare cases an old version may stop sending until it is updated; everything you
  already sent and received stays where it is.

## 1.2.0 - 2026-12-08

- FerryBeam tells you when a new version is out. On Windows and on a Mac, one click on "Update" installs it and
  reopens FerryBeam. On Android, "Update" downloads the new version inside FerryBeam and your phone then asks you
  to install it; the first time, it also asks you to allow FerryBeam to install apps. With the Windows version that
  needs no installing, "Download" gets the new version for you. On iPhone, "Update" opens FerryBeam in the App
  Store.
  To stop the reminders, turn off "Check for updates automatically" under Advanced settings.
  Earlier versions do not look for updates, so install this one yourself, as before.
- Web addresses in a message are now links: tap or click one to open it in your browser.
- Many pictures sent together stay together while they arrive: they appear as one group from the start, with empty
  places for the pictures still on their way and one line saying how many have arrived, instead of a long list of
  files. "Cancel" and "Download" under the group act on all of them. The web version shows pictures sent together
  as one group too, instead of one large picture after another.
- AVIF pictures are shown like other pictures and open in FerryBeam's picture viewer. The web version shows them
  in the page, and HEIC pictures too in Safari.
- A file you sent can be opened from the device you sent it from: tap or click it, as with a file you received.
- Windows and Mac: pasting many files no longer makes the box you type in grow over the conversation; the files
  waiting to be sent scroll.
- Web version: click a PDF's name to read it in a new tab, without saving it first.
- FerryBeam for Linux, for Ubuntu, Debian, Fedora and other distributions. It shares text and files with your
  other devices over your network, the internet or Bluetooth, and tells you when a new version is out.

## 1.1.0 - 2026-12-04

- iPhone and Android: photos you send with "+" > "Photos", or share to FerryBeam from your photo app, now arrive
  as ordinary JPEG pictures that open on any computer and website, and they are smaller, so they send faster. To
  send photos exactly as they are, turn on "Send photos as originals" where you send them; it stays on until you
  turn it off.
- Adding a device with no network: if FerryBeam isn't allowed to use Bluetooth, it asks again, and the message
  says to allow it in Settings.
- After you remove a device and only one other device is left, your messages with the removed device no longer
  appear mixed into the conversation with the remaining one; they stay in their own greyed conversation in the list.
  You can delete a removed device's whole conversation at once.
- Windows and Mac: a received file's menu has "Show in folder", which opens the folder with the file selected.
- Windows and Mac: "Save as" opens in the folder you last saved to, instead of always starting in Downloads.
- Windows: a black window no longer flashes when you open FerryBeam for the first time.
- Windows: when you uninstall FerryBeam, you can choose to delete its data on the computer as well.
- Settings are easier to find your way around: this device, files, storage, messages and appearance each have
  their own group, and only the server choices are left under Advanced settings.
- You can rename this device from Settings, or with the pencil next to its name on the Devices page.
- You can choose a light or dark look and the language, instead of following the system.
- Windows and Mac: you can make Enter start a new line and send with Ctrl+Enter (⌘+Enter on a Mac), and turn
  off notifications about new messages.
- Windows, Mac and Android: you can keep the text and file names out of notifications.
- About now shows the right version number.
- Android: FerryBeam no longer asks to show notifications the first time you open it, only once you've added
  another device.
- Android: FerryBeam opens on Chromebooks and other devices with Intel or AMD processors; it used to close
  right away.
- Web version: a Settings page, where you can rename this browser, choose whether files download
  automatically, free up space, pick light or dark and the language, and decide whether Enter sends.
  Signing out has moved there.
- You can reset this device in Settings > Advanced settings: it leaves your other devices and starts over as a
  new device. On the web version, "Sign out of this device" is now called "Reset this device".

## 1.0.0 - 2026-11-26

The first release of FerryBeam.

- Send text, photos and files between your own phones and computers — to one device or to all of them at once.
- Add a device with one pairing code: scan the QR code, or copy and paste the code.
- Works on the same Wi-Fi, across the internet, and over Bluetooth when there is no network at all.
- Picks the fastest way to reach each device by itself. Nothing to set up.
- End-to-end encrypted. Only your devices can read what you send.
- Messages for a device that is switched off are delivered when it comes back online.
- Interrupted transfers pick up where they left off.
- See whether each item is waiting, sent or delivered on each device.
- Delete an item from all your devices at once.
- Received files are kept in FerryBeam until you save them, with easy ways to free up space.
- Share to FerryBeam from other apps, drag and drop files on your computer, and get notified when something arrives.
- On a computer where you can't install anything, use FerryBeam in a web browser: open web.ferrybeam.com and scan the code with your phone.
