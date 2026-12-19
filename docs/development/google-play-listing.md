# Google Play listing

The setup, text and answers entered in Play Console for the Android app. Keep this file in step with Play
Console: change it here first, then paste. Field limits are Play Console's; the numbers in brackets are the
current lengths. Building and signing the App Bundle is in [releasing.md](releasing.md#android).

Metadata rules that apply to every field:

- No rankings, prices, awards or calls to action ("best", "#1", "free", "download now") in the name, icon or
  short description (Play metadata policy).
- Don't use other companies' trademarks (such as AirDrop or Nearby Share) in the name or short description.
- Same wording rules as the website: no weaknesses or limits listed, technology explained in plain words.

## Developer account

FerryBeam is published from a personal developer account. Google shows the account's legal name, its country
and the developer email on the store page, and the full address once an app is monetized; moving to an
organization account later is done with a Play app transfer, which keeps users, ratings and the signing key.

Personal accounts created after 13 November 2023 publish to production only after a closed test with at
least 12 testers opted in for the preceding 14 days without interruption ([Testing](#closed-test)).

## Creating the app

| Field | Value |
|---|---|
| App name | `FerryBeam` |
| Default language | English (United States) – en-US |
| App or game | App |
| Free or paid | Free (cannot be changed to paid later) |
| Package name | `app.ferrybeam`, fixed by the first upload |

### App signing

Chosen once, at the first upload, and not changeable afterwards: the FerryBeam release key becomes Play's
**app signing key** and stays the **upload key**. Builds from Play and the APK from the download site then
carry the same certificate, so a phone can move between the two without uninstalling (uninstalling deletes
FerryBeam's data and the phone must be paired again). The release workflow already signs the App Bundle with
this key, so no other key or secret is needed.

1. Play Console → the app → Test and release → App integrity → App signing → **Use a different app signing
   key** → **Export and upload a key from Java keystore**.
2. Play Console shows a download link for its PEPK tool, an encryption key and the exact command to run. Run
   it on the machine that holds the keystore (`.jks`), with the keystore path and alias from
   `key.properties`. It writes an encrypted zip.
3. Upload the zip, then trash it (it is the private key, encrypted for Google).
4. Check App integrity → App signing: the **SHA-256** of both the app signing key certificate and the upload
   key certificate must equal `ANDROID_CERT_SHA256` in `.github/workflows/release.yml`.

Google recommends a separate upload key. It adds nothing here: the same key already signs the APK on the
download site in the same workflow. Play can register a different upload key later (upload key reset) without
affecting users.

## Store listing

### English (United States) — default

| Field | Value |
|---|---|
| App name (30) | `FerryBeam` [9] |
| Short description (80) | `Send text, photos and files between your own devices. Encrypted, no account.` [76] |
| App icon | 512×512 PNG, from the app icon source |
| Feature graphic | 1024×500 PNG or JPEG, no text that repeats the name |
| Phone screenshots | 2–8, 9:16, at least 1080 px on the short side |
| Tablet screenshots | Optional; without them Play shows the phone screenshots on tablets |
| Video | None |

**Full description** (4,000):

```
FerryBeam sends text, photos and files between your own devices: your Android phone, your iPhone, your Mac, your Windows PC and more. Pair them once with a code, and everything you send arrives on your other devices, end-to-end encrypted.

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
• Share from your gallery, your files and other apps with the share menu.
• Delete an item, and its file, from every device that received it in one step.

NOTHING TO SET UP
• No account, no email, no password.
• Add a device by scanning its code, or by pasting its pairing code.
• Every setting already has the best choice.
• Transfers keep going in the background, and ones interrupted by a network change resume where they left off.
• Received files wait in FerryBeam until you save them to your phone, and old ones are easy to clear.

ONLY YOUR DEVICES CAN READ WHAT YOU SEND
• Everything is end-to-end encrypted between your devices, whichever way it travels.
• Files go from one device to another and are never stored on our servers.
• A code from one of your own devices is the only way in.
• Lost a device? Remove it from your other devices and it receives nothing new.

Install FerryBeam on two or more of your devices to get started. It's built natively for Android, iPhone, Mac and Windows, and also runs in a web browser. Get it for your other devices at ferrybeam.com.
```

### Other languages

The app itself ships in English, Simplified Chinese, Traditional Chinese and Japanese, and each of them has a
translation here (Store presence → Main store listing → Manage translations). Play shows a translation to
users whose device language matches it and the default listing to everyone else. The translations use the
same words as the app's own language files (`app/lib/l10n/app_*.arb`).

### Chinese (Simplified) – zh-CN

Shown to users whose device language is Simplified Chinese (for example in Singapore and Malaysia).

| Field | Value |
|---|---|
| App name (30) | `FerryBeam` |
| Short description (80) | `在自己的设备之间互传文字、照片和文件，端到端加密，无需注册。` [30] |

**Full description:**

```
FerryBeam 在你自己的设备之间互传文字、照片和文件：Android 手机、iPhone、Mac、Windows 电脑等。用一个码配对一次，之后发送的内容都会到达你的其他设备，全程端到端加密。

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
• 在相册、文件和其他应用中通过分享菜单直接发送。
• 一步就能把某条内容及其文件从所有收到它的设备上删除。

无需设置
• 无需账号、邮箱或密码。
• 扫描另一台设备的二维码，或粘贴它的配对码，即可添加设备。
• 每项设置都已是最佳选择。
• 传输在后台继续进行；因网络变化而中断的传输会从中断处继续。
• 收到的文件先保存在 FerryBeam 中，你可以存到手机里，旧文件也很容易清理。

只有你的设备能读取你发送的内容
• 无论走哪条路径，内容都在你的设备之间端到端加密。
• 文件从一台设备直达另一台，从不存储在我们的服务器上。
• 只有用你自己设备上的码才能加入。
• 设备丢了？在其他设备上移除它，它就不会再收到任何新内容。

在两台或更多设备上安装 FerryBeam 即可开始使用。FerryBeam 为 Android、iPhone、Mac 和 Windows 原生打造，也可以在网页浏览器中使用。其他设备的版本请到 ferrybeam.com 下载。
```

### Chinese (Traditional) – zh-TW, Chinese (Hong Kong) – zh-HK

Shown to users whose device language is Traditional Chinese. Play keeps Taiwan and Hong Kong apart: paste the
same text into both, so that Hong Kong users also see Chinese. The wording is Taiwan's (裝置, 檔案, 網路), as
in the app.

| Field | Value |
|---|---|
| App name (30) | `FerryBeam` |
| Short description (80) | `在自己的裝置之間互傳文字、照片和檔案，端對端加密，免註冊。` [29] |

**Full description:**

```
FerryBeam 讓你在自己的裝置之間互傳文字、照片和檔案：Android 手機、iPhone、Mac、Windows 電腦等。用一組碼配對一次，之後傳送的內容都會送到你的其他裝置，全程端對端加密。

點對點，無論裝置在哪裡
檔案不會先上傳到雲端再下載。FerryBeam 讓你的裝置彼此直接連線，並自動選擇最佳路徑：
• 在同一個 Wi-Fi 下，裝置之間全速直連，不需要網際網路。
• 在不同網路下，FerryBeam 會跨越網際網路，在兩台裝置之間建立直連路徑。
• 網路不允許直連時，由加密中繼代為傳遞資料；一旦可以直連，FerryBeam 會自動切回直連。
• 完全沒有網路時，距離較近的兩台裝置會透過藍牙連線。

所有裝置，一個對話
• 傳給某一台裝置，或一次傳給所有裝置。
• 每則內容都會顯示它在每台裝置上是等待中、已送出還是已送達。
• 傳給已關機裝置的文字，會在它開機後送達。
• 在相簿、檔案和其他應用程式中，透過分享選單直接傳送。
• 一個步驟就能把某則內容及其檔案，從所有收到它的裝置上刪除。

無需設定
• 不需要帳號、電子郵件或密碼。
• 掃描另一台裝置的 QR 碼，或貼上它的配對碼，即可新增裝置。
• 每項設定都已是最佳選擇。
• 傳輸會在背景繼續進行；因網路變化而中斷的傳輸，會從中斷處繼續。
• 收到的檔案會先保存在 FerryBeam 中，你可以存到手機裡，舊檔案也很容易清理。

只有你的裝置能讀取你傳送的內容
• 無論走哪條路徑，內容都在你的裝置之間端對端加密。
• 檔案從一台裝置直達另一台，從不儲存在我們的伺服器上。
• 只有用你自己裝置上的碼才能加入。
• 裝置遺失了？在其他裝置上移除它，它就不會再收到任何新內容。

在兩台或更多裝置上安裝 FerryBeam 即可開始使用。FerryBeam 為 Android、iPhone、Mac 和 Windows 原生打造，也可以在網頁瀏覽器中使用。其他裝置的版本請到 ferrybeam.com 下載。
```

### Japanese – ja-JP

Shown to users whose device language is Japanese. Polite style (です・ます), and a half-width space between
Japanese and Latin letters or digits, as in the app.

| Field | Value |
|---|---|
| App name (30) | `FerryBeam` |
| Short description (80) | `自分のデバイスの間でテキスト、写真、ファイルを送受信。暗号化、アカウント不要。` [39] |

**Full description:**

```
FerryBeam は、自分のデバイスの間でテキスト、写真、ファイルを送り合えるアプリです。Android スマートフォン、iPhone、Mac、Windows パソコンなどに対応しています。一度コードでペアリングすれば、送ったものはすべてエンドツーエンドで暗号化され、ほかのデバイスに届きます。

デバイスがどこにあっても、直接つながる
ファイルをいったんクラウドにアップロードして、またダウンロードする必要はありません。FerryBeam はデバイス同士を直接つなぎ、最適な経路を自動で選びます。
• 同じ Wi-Fi なら、インターネットがなくても、デバイス同士が直接つながって最大速度で転送します。
• 別々のネットワークにいるときは、インターネット越しに 2 台のデバイスの間に直接の経路を開きます。
• ネットワークの都合で直接つながれないときは、暗号化された中継がデータを受け渡し、直接つながれるようになればすぐに切り替えます。
• ネットワークがまったくないときは、近くにある 2 台が Bluetooth でつながります。

すべてのデバイスと、ひとつの会話で
• 1 台のデバイスにも、すべてのデバイスにもまとめて送れます。
• 送った項目ごとに、各デバイスで送信待ち・送信済み・配信済みのどれなのかがわかります。
• 電源が切れているデバイスに送ったテキストは、電源が入るとすぐに届きます。
• ギャラリーやファイル、ほかのアプリから、共有メニューで送れます。
• 項目とそのファイルを、受信したすべてのデバイスから一度に削除できます。

設定は必要ありません
• アカウントもメールアドレスもパスワードも不要です。
• デバイスの追加は、コードをスキャンするか、ペアリングコードを貼り付けるだけです。
• すべての設定は、最初から最適な状態になっています。
• 転送はバックグラウンドでも続き、ネットワークの切り替わりで中断した転送は、中断したところから再開します。
• 受け取ったファイルは、スマートフォンに保存するまで FerryBeam 内に保管され、古いものはかんたんに整理できます。

送った内容を読めるのは、自分のデバイスだけ
• どの経路を通っても、内容はデバイス間でエンドツーエンドで暗号化されます。
• ファイルはデバイスからデバイスへ直接届き、私たちのサーバーに保存されることはありません。
• 参加するには、自分のデバイスに表示されるコードが必要です。
• デバイスをなくしたときは、ほかのデバイスから削除すれば、新しい内容は届かなくなります。

2 台以上のデバイスに FerryBeam をインストールすれば、すぐに使い始められます。Android、iPhone、Mac、Windows 向けのネイティブアプリで、Web ブラウザでも使えます。ほかのデバイス用は ferrybeam.com から入手できます。
```

### Store settings

| Field | Value |
|---|---|
| App category | Productivity |
| Tags | File transfer, Productivity (pick the closest ones Play offers) |
| Email | `support@ferrybeam.com` |
| Website | `https://ferrybeam.com/` |
| Phone | Empty |

## App content

Monitor and improve → App content (Policy and programs → App content).

| Declaration | Answer |
|---|---|
| Privacy policy | `https://ferrybeam.com/privacy/` |
| Ads | No, the app does not contain ads |
| App access | All functionality is available without any access restrictions (there is no sign-in; a second device is needed, as the description says) |
| Content rating | See [Content rating](#content-rating) |
| Target audience | 13–15, 16–17, 18 and over; not designed to appeal to children |
| News app | No |
| Data safety | See [Data safety](#data-safety) |
| Government app | No |
| Financial features | My app doesn't provide any financial features |
| Health | My app does not have any health features |
| Advertising ID | No. The merged manifest has no `com.google.android.gms.permission.AD_ID` |
| Foreground service permissions | See [Foreground service](#foreground-service) |

### Content rating

IARC questionnaire, category **All other app types** (utility and productivity). Answer **No** to every
question. In particular:

- Users interacting or exchanging content: **No.** Users send only to their own paired devices, never to
  other people.
- Shares the user's current physical location with other users: **No.**
- Digital purchases: **No.**
- Unrestricted internet or web browser: **No.**

Expected result: Everyone / PEGI 3 / USK 0 and the equivalent in other regions.

### Data safety

The answers follow from the privacy policy and the [server API](../reference/server-api.md). Under Play's
rules, data that is end-to-end encrypted so that only the sender and recipient can read it is not
"collected", so messages, photos and files are not declared. Data sent off the device by an SDK is collected
by the app, so Google ML Kit's diagnostics are declared.

| Question | Answer |
|---|---|
| Does your app collect or share any of the required user data types? | Yes |
| Is all of the user data collected by your app encrypted in transit? | Yes (QUIC/TLS to our servers; HTTPS for ML Kit) |
| Account creation | My app does not allow users to create an account |
| Do you provide a way for users to request that their data is deleted? | Yes (by email to support; a device's registration is also deleted after 180 days without use) |

Data types (everything else: not collected):

| Data type | Collected | Shared | Ephemeral | Required or optional | Purposes | Source |
|---|---|---|---|---|---|---|
| Device or other IDs | Yes | No | No | Required | App functionality; Analytics | The device's public key registered with our server to deliver text; ML Kit's per-installation identifier |
| App info and performance → Diagnostics | Yes | No | No | Required | Analytics | ML Kit performance figures and error codes when the QR scanner is used |

Not declared, and why:

- Messages, photos and videos, files: end-to-end encrypted between the user's own devices.
- IP addresses: used to connect devices and kept in server logs for up to 30 days; no location is inferred
  from them.
- Device names: carried inside end-to-end encrypted data only.
- Push token: the Android app registers none.

### Foreground service

`TransferService` uses the type `dataSync` (`FOREGROUND_SERVICE_DATA_SYNC`).

| Field | Value |
|---|---|
| Use case | Network transfer: Upload or download |
| Description | When the user sends a file to, or receives a file from, another of their own devices, FerryBeam keeps the transfer running while the user switches to another app or turns the screen off, and shows its progress in a notification. The service stops when no transfer is left. |
| Impact if deferred or interrupted | The transfer pauses; the file the user is waiting for on their other device does not arrive until FerryBeam runs again, when it resumes where it stopped. |
| Video | Link to an unlisted YouTube video (script below) |

Video script (about 40 seconds, screen recording on the phone, a computer with FerryBeam next to it):

1. Open FerryBeam on the phone; the computer is already paired and shown in the conversation.
2. Tap **+**, choose a large video file (a few hundred MB), and send it to the computer.
3. While the progress bar moves, swipe home and open another app.
4. Pull down the notification shade: FerryBeam's notification shows the transfer progress.
5. Show the computer receiving the file, then the notification disappearing when the transfer completes.

## Closed test

Test and release → Testing → Closed testing.

- Track: a closed track ("Alpha"), countries: **all**.
- Testers: an email list of at least 15 Google accounts (12 required; the extra ones keep the count above 12
  if someone leaves, which would restart the 14 days). Include a few real users who give feedback.
- Share the opt-in link with the testers, plus these instructions:

```
Thanks for testing FerryBeam. It sends text, photos and files between your own devices.

1. Open the opt-in link, choose "Become a tester", then install FerryBeam from Google Play.
2. On a computer (or a second phone), open https://web.ferrybeam.com in a browser. It works as a second device.
3. In the browser, choose "Add device"; on the phone, choose "Add device" → "Scan code" and scan the code shown in the browser.
4. Send a few messages, a photo and a file both ways. Please do this on several different days during the test.
5. Stay opted in for at least 14 days. Tell us anything that was confusing or didn't work.
```

After 14 days: Dashboard → **Apply for production**. The form asks about the closed test (how testers were
recruited, how they used the app, the feedback received), the app (its purpose and audience) and production
readiness (what changed in response to feedback). Answer from what actually happened in the test.

## Releases

For each Android release the release workflow uploads the artifact `android-play`
(`FerryBeam-X.Y.Z.aab`) next to the download site's APK ([releasing.md](releasing.md#automated-release)).
Download it from the workflow run and create a release on a track:

- Testing first (internal or closed), then promote the same release to production.
- Release name: the version, `X.Y.Z`.
- Release notes (500 per language): the version's entry in `CHANGELOG.md` (en-US), `docs/changelog/zh.md`
  (zh-CN), `docs/changelog/zh-hant.md` (zh-TW and zh-HK) and `docs/changelog/ja.md` (ja-JP), shortened.

## Pricing and availability

- Price: Free.
- Countries and regions: all that Play offers. Google Play is not available in China mainland.
- Devices: phones and tablets. Chromebooks receive the ARM build only if they support ARM apps; the bundle
  has no x86 code.
