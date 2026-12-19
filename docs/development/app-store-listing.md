# App Store listing

The text and answers entered in App Store Connect for the iPhone app. Keep this file in step with App Store
Connect: change it here first, then paste. Field limits are App Store Connect's; the numbers in brackets are
the current lengths.

Metadata rules that apply to every field:

- Don't name other mobile platforms (Android) in public metadata or screenshots (App Review Guideline 2.3.10).
  Mac, Windows and computers are fine. Review notes are private and may name Android.
- Don't use other companies' trademarks (such as AirDrop) in the name, subtitle or keywords.
- Same wording rules as the website: no weaknesses or limits listed, technology explained in plain words.

## English (U.S.) — primary language

### App information

| Field | Value |
|---|---|
| Name (30) | `FerryBeam: File Transfer` [24] |
| Subtitle (30) | `Send text & photos to yourself` [30] |
| Primary category | Productivity |
| Secondary category | Utilities |
| Content rights | Does not contain, show or access third-party content |

### Version page

**Promotional text** (170):

```
Text, photos and files, straight from one of your devices to another: on the same Wi-Fi, across the internet, or over Bluetooth. No account, end-to-end encrypted.
```

**Description** (4,000):

```
FerryBeam sends text, photos and files between your own devices: your iPhone, your Mac, your Windows PC and more. Pair them once with a code, and everything you send arrives on your other devices, end-to-end encrypted.

PEER-TO-PEER, WHEREVER YOUR DEVICES ARE
Your files don't go up to a cloud and back down. FerryBeam connects your devices to each other and picks the best path by itself:
• On the same Wi-Fi, devices connect straight to each other at full speed, with no internet needed.
• On different networks, FerryBeam opens a direct path between the two devices across the internet.
• When a network won't allow a direct path, an encrypted relay passes the data along, and FerryBeam moves back to a direct path as soon as one opens.
• With no network at all, two devices close together connect over Bluetooth.

ONE CONVERSATION WITH ALL YOUR DEVICES
• Send to one device or to all of them at once.
• Every item shows whether it's waiting, sent or delivered on each device.
• Text sent to a device that's switched off arrives as soon as it's back.
• Share from Photos, Files and other apps with the share sheet.
• Delete an item, and its file, from every device that received it in one step.

NOTHING TO SET UP
• No account, no email, no password.
• Add a device by scanning its code, or by pasting its pairing code.
• Every setting already has the best choice.
• Transfers interrupted by a network change resume where they left off.
• Received files wait in FerryBeam until you save them to Photos or Files, and old ones are easy to clear.

ONLY YOUR DEVICES CAN READ WHAT YOU SEND
• Everything is end-to-end encrypted between your devices, whichever way it travels.
• Files go from one device to another and are never stored on our servers.
• A code from one of your own devices is the only way in.
• Lost a device? Remove it from your other devices and it receives nothing new.

Install FerryBeam on two or more of your devices to get started. It's built natively for iPhone, Mac and Windows. Download it for your computer at ferrybeam.com.
```

**Keywords** (100, comma-separated, no spaces; words of the name, subtitle and category are already indexed and need
no repeating) [96]:

```
share,clipboard,p2p,bluetooth,wifi,offline,encrypted,computer,pc,mac,paste,video,document,nearby
```

| Field | Value |
|---|---|
| Support URL | `https://ferrybeam.com/support/` |
| Marketing URL | `https://ferrybeam.com/` |
| Copyright | `2026 Xiao Gong` |
| Screenshots | Six pictures, each making one point: the connection is picked automatically (the hero); phone, Mac, PC and the web version all send to each other; Bluetooth when there is no network; text as well as files; no account and end-to-end encryption; the web version for a computer where nothing can be installed. They are not kept in the repository: they are rendered when needed into `app/build/store/en/0.png` to `5.png` (1320×2868), and App Store Connect holds the ones in use. The hero image is drawn in `docs/images/src/appstore-hero.html` and the others in `docs/images/src/appstore-shot.html`, which puts a headline, and for some a drawing or the web version's page, over a screen rendered by `app/test/screenshots_ui_test.dart` (its `store` group, with content written for the page); the commands are at the top of each file. Change a headline in the HTML files and the content of a screen in the test. The required slot is "iPhone with Dynamic Island (medium display)", 1206×2622; App Store Connect scales them to every other iPhone size. Scale each picture to that size before uploading: `sips -z 2622 1206 <in> --out <out>`. The pictures name no other phone platform: "phone", "PC" and "web" are as far as they go. Chinese text, in the headlines and in the app's screens, is set in Noto Sans SC (open source; the pages fetch it from Google Fonts and the test reads the font file named by `FB_SHOTS_CJK`), so the pictures come out the same on every computer |

### App Review information

| Field | Value |
|---|---|
| Sign-in required | **No** (untick; FerryBeam has no accounts) |
| Contact | The account holder's name, phone and email |
| Attachment | The demo video (pairing, then sending both ways between an iPhone and the web version). The attachment does not carry over to a new version: upload it again on every version page, since the notes refer to it. Re-record it only when the pairing or sending flow visibly changes |

**Notes** (4,000):

```
FerryBeam sends text, photos and files between a person's own devices. There is no account and no sign-in.

FerryBeam needs a second device to do anything useful: a device can only send to other devices it has been paired with. The attached video shows the full flow on an iPhone and the web version in a browser: pairing with a QR code, then sending text, a photo and a file in both directions.

The easiest way to try it needs only the iPhone and any computer with a web browser (nothing to install, no sign-in):
1. On the computer, open https://web.ferrybeam.com in Safari, Chrome or Edge. The page shows a QR code.
2. On the iPhone, open FerryBeam, choose "Add device", then "Scan code", and scan the QR code on the computer's screen. The two devices are now paired.
3. On the iPhone, type a message or choose + to send a photo or file. It appears on the web page, with "Delivered" under it on the iPhone. Messages and files sent from the web page appear on the iPhone the same way.

Two iPhones work as well: open FerryBeam on both, choose "Add device" on each, then on one of them choose "Scan code" and scan the QR code shown on the other.

Permissions:
- Camera: scanning the pairing QR code; asked when the user chooses "Scan code".
- Bluetooth: transferring between nearby devices when there is no network.
- Local network: connecting directly to the user's other devices on the same Wi-Fi; iOS may ask when the app starts.
- Notifications: telling the user that something arrived from another of their devices; asked after the first device is paired.
- Photos (add only): saving a received photo or video; asked when the user chooses "Save to Photos".

Servers: content is end-to-end encrypted between the user's devices. Our servers help devices reach each other across the internet, pass along encrypted data when no direct path exists, and hold encrypted text for a device that is switched off (deleted on delivery, at the latest after 7 days). They cannot read content and never store files.

Encryption: the app uses standard algorithms (TLS 1.3 over QUIC, X25519, ChaCha20-Poly1305, Ed25519, BLAKE3) for authentication and end-to-end encryption of the user's own data.
```

## Simplified Chinese (zh-Hans) — optional localization

The app itself ships in English and Simplified Chinese. Adding this localization shows Chinese text in
storefronts whose users prefer Simplified Chinese (for example Singapore and Malaysia). China mainland is not
offered.

| Field | Value |
|---|---|
| Name (30) | `FerryBeam：文件传输` [14] |
| Subtitle (30) | `手机电脑互传文字和照片，无需注册` [16] |
| Screenshots | The same six pictures in Chinese, made and scaled the same way (`lang=zh`, into `app/build/store/zh/`) |

**Promotional text:**

```
文字、照片和文件，从你的一台设备直达另一台：同一 Wi-Fi、跨越互联网，或在没有网络时通过蓝牙。无需注册，端到端加密。
```

**Description:**

```
FerryBeam 在你自己的设备之间互传文字、照片和文件：iPhone、Mac、Windows 电脑等。用一个码配对一次，之后发送的内容都会到达你的其他设备，全程端到端加密。

点对点，无论设备在哪里
文件不会先上传到云端再下载。FerryBeam 让你的设备彼此直连，并自动选择最佳路径：
• 在同一 Wi-Fi 下，设备之间全速直连，不需要互联网。
• 在不同网络下，FerryBeam 跨越互联网在两台设备之间打通直连路径。
• 网络不允许直连时，由加密中转代为传递数据；一旦能直连，FerryBeam 会自动切回直连。
• 完全没有网络时，相距较近的两台设备通过蓝牙连接。

所有设备，一个对话
• 发给某一台设备，或一次发给所有设备。
• 每条内容都显示它在每台设备上是等待中、已发送还是已送达。
• 发给已关机设备的文字，会在它开机后送达。
• 在“照片”“文件”和其他应用中通过分享菜单直接发送。
• 一步就能把某条内容及其文件从所有收到它的设备上删除。

无需设置
• 无需账号、邮箱或密码。
• 扫描另一台设备的二维码，或粘贴它的配对码，即可添加设备。
• 每项设置都已是最佳选择。
• 因网络变化而中断的传输会从中断处继续。
• 收到的文件先保存在 FerryBeam 中，你可以存到“照片”或“文件”，旧文件也很容易清理。

只有你的设备能读取你发送的内容
• 无论走哪条路径，内容都在你的设备之间端到端加密。
• 文件从一台设备直达另一台，从不存储在我们的服务器上。
• 只有用你自己设备上的码才能加入。
• 设备丢了？在其他设备上移除它，它就不会再收到任何新内容。

在两台或更多设备上安装 FerryBeam 即可开始使用。FerryBeam 为 iPhone、Mac 和 Windows 原生打造。电脑版请到 ferrybeam.com 下载。
```

**Keywords:**

```
传文件,发送文件,剪贴板,蓝牙,局域网,无网络,加密,点对点,同步,跨设备,视频,文档,无线,复制粘贴
```

## App Privacy

| Field | Value |
|---|---|
| Privacy policy URL | `https://ferrybeam.com/privacy/` |
| Data collection | Yes, the app collects data |
| Data type | Identifiers → **Device ID** |
| Purpose | App Functionality |
| Linked to the user's identity | Yes (Apple counts anything that is personal data under privacy laws, such as a persistent device identifier, as linked) |
| Used for tracking | No |

Why only Device ID: each device registers its public key with the server so that text can be delivered to it
(kept until it unregisters or 180 days without use). Message content and files are end-to-end encrypted and
cannot be read by us, so they are not "collected" in Apple's sense. The app has no analytics, crash
reporting, advertising, contacts or location access.

## Export compliance

Answered per build in App Store Connect (TestFlight → the build → Manage):

- Encryption type: **Standard encryption algorithms instead of, or in addition to, the encryption in Apple's
  operating system** (QUIC/TLS and end-to-end encryption in the Rust core).
- Available in France: **No.** With that answer no documentation is required.

Adding France later means uploading a French encryption declaration under App Information → App Encryption
Documentation first.

## China mainland

Not offered. App Store Connect's App Compliance page requires, for China mainland, an ICP filing number that
matches the MIIT filing, and a Security Assessment (proof and report from the National Internet Security
Management Service Platform, with the provider's official seal) for apps with features such as end-to-end
encrypted messaging.

## Age rating

Answer **None / No** to every question. In particular:

- Messaging and Chat: **No.** Users send only to their own paired devices, never to other people.
- User-Generated Content, Social Media: **No**, for the same reason.
- Unrestricted Web Access: **No.** The app has no web browser.
- Parental Controls, Age Assurance, Advertising: **No.**

Expected result: 4+.

## Pricing and availability

- Price: Free.
- Availability: all countries and regions except China mainland and France (173 of 175). France needs a
  French encryption declaration; China mainland needs an ICP filing and a Security Assessment (see below).
- iPhone and iPad apps on Apple silicon Macs: **off** (FerryBeam has a native Mac app; the iPhone build is
  not tested on Mac).
- Apple Vision Pro: **off**.
- Distribution: Public.
