# iOS 端

状态（2026-11-16 完成并合入 `main`；2026-11-19 加了蓝牙，见文末）：第 1–3 步的前台部分已完成。应用能在 iPhone 上构建、安装、运行，
与 Mac 的配对、双向文字、双向文件已在真机实测通过（哈希一致）。工程结构、构建命令和验证记录见 `docs/app.md` 第 10 节，
工具链踩坑见 `docs/app-toolchain.md` 第 9 节。下面是计划、取舍和还没做的事。

## 能复用什么（实际情况）

| 部分 | iOS 上的情况 |
|---|---|
| 核心库 `crates/ferrybeam-core` | 直接复用，未改。iOS 上编译需要桥接层锁定 libc 0.2.189（见下文"依赖问题"） |
| 界面与状态管理（`app/lib`） | 直接复用。只为 iOS 改了启动页的几句文案（"这台 iPhone"）、把传输状态同步给 iOS 的后台收尾 |
| 桥接层（`app/rust`） | 直接复用。`keys.rs` / `apple.rs` 早已为 iOS 写好条件编译，未改源码；只改了 `Cargo.lock` |
| 平台集成 | Swift：`ios/Runner/` 下的 `PhoneIntegration.swift`、`KeyVault.swift`、`NetworkWatcher.swift`、`FilePicker.swift` |

## 已定的取舍

- **局域网发现（mDNS）在 iOS 上关闭**（`enable_mdns = false`，`lib/main.dart`）。核心库的 mDNS 实现
  （`iroh-mdns-address-lookup` / `swarm-discovery`）自己开 UDP 5353 组播套接字，iOS 上这需要苹果特批的
  `com.apple.developer.networking.multicast` 权限，我们没有，也不能自己加。影响见本文末尾的表。
  **待办**：向苹果申请这个权限（developer.apple.com 的 Multicast Networking Entitlement Request，需要说明用途）；
  或者改为通过系统 Bonjour 接口（`NWBrowser` / `NWListener`，只需要"本地网络"权限）发布和浏览，
  需要先实测核心库发出的 DNS-SD 记录能否被 `NWBrowser` 看到。`Info.plist` 已经声明了 `NSBonjourServices = _ferrybeam._udp`。
- **"本地网络"权限**：`NSLocalNetworkUsageDescription` 已写（中英文，与 macOS 同一句话），用户拒绝后同一 Wi-Fi 下也只能走中转。
  **弹框时机是第一次打开应用**（老板对 dev 包和正式包都是首次打开就看到了框，那时还没有任何配对）。原因：iroh 默认开着
  端口映射（`PortmapperConfig::Enabled`，UPnP / PCP / NAT-PMP），端点一绑定就去探测局域网网关，这就是"访问本地网络"。
  核心库没有暴露关掉它的配置（`crates/ferrybeam-core/src/net.rs` 用的是 iroh 默认值），所以应用层做不到"在真正要用局域网的
  时刻先解释、再弹框"。方案和待决定的事见下文"本地网络权限的说明时机"。
- **设置页的"文件保存位置"**已去掉（2026-11-16，收到的文件存应用内部），改为"存储空间"，见 `docs/app.md` 第 11 节。
- **启动画面**跟随系统深浅色（`LaunchBackground` 颜色资源，浅色 `#EEF1F4`、深色 `#0E141A`，与应用背景 `fog` 一致），深色模式下不闪白。
- **私钥**：数据保护钥匙串，随机 32 字节 KEK，`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不同步 iCloud，
  显式指定本应用的访问组 `<团队 ID>.<Bundle ID>`。与 macOS 不共用代码，理由写在 `ios/Runner/KeyVault.swift` 开头：
  macOS 那套检查针对的是同一用户的程序都能打开的文件钥匙串（访问列表、分区、禁止弹框），iOS 只有数据保护钥匙串，
  应用之间的隔离由系统按访问组强制，项上没有访问列表和分区可查。拿不到 KEK 时拒绝启动（`keychain_unavailable`），
  KEK 打不开身份文件时报 `identity_key_mismatch`，启动页行为与 macOS 相同，文案换成"这台 iPhone"。
- **数据目录不进备份**（`isExcludedFromBackup`）：KEK 是 `…ThisDeviceOnly`，不会跟着备份到新手机；如果身份文件进了备份，
  换新手机后会落到 `identity_key_mismatch` 启动页。不备份时新手机直接作为新设备开始。
  收到的文件现在在数据目录里（`files/received/`），**同样不进备份**；要长期保留的由用户存到"照片"或"文件"（design.md 14.2）。
- **收到的文件**（2026-11-16 起）存在应用内部 `Library/Application Support/FerryBeam/files/received/`，"文件"App 看不到。
  点文件：图片在应用内看，其他用 Quick Look（`QLPreviewController`，关闭 Markup）；"保存"把图片 / 视频存到"照片"
  （只写入权限 `NSPhotoLibraryAddUsageDescription`），其他文件弹"存储到文件"；"用其他应用打开"是系统分享菜单。
  `UIFileSharingEnabled` 和 `LSSupportsOpeningDocumentsInPlace` 已去掉（主管决定，2026-11-16）："文件"App 里不再有 FerryBeam 文件夹，
  暴露面更小。导出走"存储到文件"，不受影响。
- **发送的文件**：选好的文件仍先复制到 `Library/Caches/outbox/<n>/`，然后交给核心库 `send_files_moving` 移进
  `files/sent/`，按相对位置记录；Caches 被系统清理不再影响已发出的文件。`lib/state/outbox.dart` 用来清掉空目录和发送失败留下的副本。
- **发送文件**：点"+"弹出系统菜单"照片 / 文件"，分别打开 `PHPickerViewController`（不需要相册权限）和
  `UIDocumentPickerViewController`。选中的文件复制到 `Library/Caches/outbox/<n>/`（与 Android 的 `cache/outbox` 同一做法），
  因为核心库要按路径在对方下载完之前一直提供这个文件。**已知限制**：存储紧张时 iOS 可能在应用没运行时清理 Caches，
  很久以前发出、对方一直没下载的文件之后就取不到了。
  **清理**（`lib/state/outbox.dart`，安全审查后）：本机删除条目时立即删掉它的副本；"作为新设备重新开始"时清空 outbox；
  每次启动读完整时间线，删掉没有任何条目指向、且一小时内没改动过的副本（别的设备删掉的条目在这里清；一小时是给
  刚选好、还在准备发送的文件留的余量）。**不**在"现有成员都下载完"时删：以后加入的设备可能还要。
  Android 后来（ea925c7）并入了同一套清理规则：分享进来的和用"+"选的文件都放在 `cache/outbox/<n>/`，由 `outbox.dart` 清理；
  真机上的效果还没验证（见 `docs/app.md`"Android 发送文件副本的清理"）。
  从别的应用分享进来的文件（第 5 步的分享扩展）也由主应用移进同一个 `Library/Caches/outbox/<n>/`，走同一套清理规则，见下文"分享扩展"。
- **后台**：进入后台时 `beginBackgroundTask` 申请时间（约 30 秒）；有传输时一直持有到传完或时间用完，
  没有传输时 5 秒后（让刚发的文字同步完）就交还。时间用完后系统挂起应用，`.fbpart` 留着，回到前台时
  `NetworkWatcher.poke()` 让核心库重查连接，下载自动续传。更长的后台传输需要别的机制（`BGContinuedProcessingTask` 等），没有做。
- **通知**：只在应用不在前台时发（与其他平台一致）。权限在**有了另一台设备时**就问（第一次配对成功后，或已配对的设备启动时；机主 2026-11-20 定），好让后台推送能显示；iOS 只弹一次框，用户拒绝后要到系统设置里打开。所有通知属于同一个类别，带
  `hiddenPreviewsBodyPlaceholder`（"收到新内容" / "New item"）：用户在系统里设了不显示预览时，锁屏上只显示这句，
  不露出文件名或文字内容。不加应用自己的开关。应用被挂起或没运行时，别的设备经信箱发来的内容由 APNs 推送 +
  通知服务扩展提醒（第 4 步，见下文"后台推送与通知服务扩展"）。
- **设备名**：`UIDevice.current.name`。iOS 16 起没有特殊权限时只返回"iPhone"，所以默认设备名就是"iPhone"。
- **签名**：自动签名，团队 365SB2575S，Xcode 选用现有的"iOS Team Provisioning Profile: *"。开发描述文件签的包一定带
  `get-task-allow`（允许挂调试器），Xcode 不允许在开发描述文件下去掉它；真正分发时用的分发描述文件本身不带。
  **2026-11-20 起（分享扩展）需要显式 App ID 和 App Group**，通配描述文件不再够用，见下文"分享扩展 · 签名"。
- **带测试钩子的包是 `dev` 风味**：Bundle ID `app.ferrybeam.dev`、显示名"FerryBeam Dev"，独立的数据容器和钥匙串访问组；
  带钩子却不是 `dev` 风味的包一启动就退出。`dev` 风味在前台时关掉自动锁屏（`isIdleTimerDisabled`），免得慢速测试传输中途被挂起；正式包不这样做。

## 依赖问题（已绕过，需要上游修）

libc 0.2.190 起把 `in6_ifreq`、`RTM_*`、`RTAX_*` 等声明限定为仅 macOS，iroh 依赖的 `netdev` 0.46.3 和 `netwatch` 0.19.3
因此在 iOS 上编不过。桥接层的 `app/rust/Cargo.toml` 显式依赖 `libc = "=0.2.189"`，mio 因此停在 1.2.4（mio 1.2.5 要求 libc ≥ 0.2.190），
`cargo update` 不会把它们冲掉。上游：netdev 的修复 shellrow/netdev#192、#195 还没发版；netwatch 主线也还在用这些常量。
**解除条件**：netdev 与 netwatch 发布修复版本、iroh 跟进之后删掉这一行（详见 `docs/app-toolchain.md` #45）。
根工作区（核心库、命令行端、服务端）的 `Cargo.lock` 没动，那里不编 iOS；核心库将来要单独为 iOS 编时会遇到同样的问题。

## 应用更新后数据容器路径会变（安全审查 A，已实测）

实测：用 `devicectl device install` 把新构建的 dev 包装在旧包上，数据容器从
`/var/mobile/Containers/Data/Application/5D296BC6-…` 变成 `…/7B010042-…`，里面的数据原样搬过去（身份、数据库都在）。
iOS 每次更新应用都可能这样，苹果也说明不要保存容器内的绝对路径。

**现状**：核心库按相对数据目录的位置记录内部文件（design.md 14.3），收到和要发的文件都在内部，数据目录每次启动重新传入；
outbox 里的副本不被任何条目引用，只按时间清理。更新后路径是否仍然正确需要在真机上再做一次"装新包覆盖旧包"验证（由主管安排）。

## 本地网络权限的说明时机（待主管决定）

目标：不在首次启动加任何东西；在第一次真要用局域网时先用一句话说明（"同一 Wi-Fi 下直接传，更快，也不经过外网"），再让系统弹框。

现状做不到，因为弹框由节点启动时 iroh 的端口映射触发（见上文）。可行的做法：

1. 核心库加一个配置项（例如 `enable_portmapper`，或更一般的"暂不访问局域网"），桥接层透传。iOS 上在说明出现之前关掉它；
   说明出现过一次之后（应用记住这一点）打开，下一次启动生效，或者核心库提供运行中切换。
2. 说明出现的时机：**第一次打开"添加设备"**（显示二维码和扫码两条路都从这里进）。理由：配对是第一次真正可能用到局域网的
   时刻——加入方会连配对码里的局域网地址，配对后双方也会尝试对方的局域网地址；而首次启动时还没有任何其他设备，
   局域网没有用处。说明用一张小卡片，一句话加"知道了"，不是选择，不点也不影响配对；之后系统的框会在连接时弹出。
3. 代价：关掉端口映射期间，家用路由器上的 UPnP / NAT-PMP 帮不上忙，经互联网直连的成功率略降（蜂窝网络本来就没有这些）。
   配对后就打开，影响只在配对之前。

不改核心库的替代：维持现状，靠系统框里我们写的那句说明（`NSLocalNetworkUsageDescription`）。

## 待办（主管决定暂不做）

- ~~文件条目上"在'文件'中显示"的按钮~~：收到的文件不再放在"文件"App 里，改为"保存"。
- ~~下载中的 `.fbpart` 在"文件"App 里不显示~~：已随内部存储解决。

## 下一步（按原顺序）

1. ~~工具链最小验证~~（完成）。局域网发现的格式：见上文，iOS 先关闭 mDNS。
2. ~~前台功能~~：配对、收发文字和文件、与 Mac 互通已实测；与 Android / Windows / 命令行端互通由测试工程师的脚本验收。
3. 局域网发现接入 Bonjour 或申请组播权限；"本地网络"权限的说明时机（见上文，需要核心库配合）。
4. ~~后台推送与通知服务扩展；服务端增加 APNs~~（代码完成 2026-11-20，真实推送未验证，见下文"后台推送与通知服务扩展"）。
5. ~~分享扩展~~（2026-11-20 写完，模拟器上实测通过；真机签名要机主先建 App ID / App Group，见下文"分享扩展"）。
6. 上架所需的隐私说明与审核材料（包括出口合规声明 `ITSAppUsesNonExemptEncryption`，没有替公司填）：进行中，见下文"上架准备"。

## 上架准备（2026-11-24）

已做（开发这边）：

- **隐私清单** `ios/Runner/PrivacyInfo.xcprivacy`（已加进 Runner 的资源）：不追踪；申明我们自己代码用到的"需说明理由的接口"——
  文件时间戳（核心库的 `stat` 系列，Swift 读分享扩展条目的日期；C617.1、3B52.1）、磁盘空间（核心库 `statfs` / `statvfs`，
  写入前检查和空间不足提醒；E174.1）、开机时长（`BleLink.swift` 的 `systemUptime`，算间隔；35F9.1）。
  依据是 `nm -u` 查各二进制的导入符号：两个扩展都没用到这些接口；Flutter 和插件（`file_selector`、`mobile_scanner`）自带清单。
  核心库加新的系统调用后要重查。没写 `NSPrivacyCollectedDataTypes`：收集数据的申明以 App Store Connect 里机主填的隐私问卷为准。
- **只支持 iPhone**：所有 target 的 `TARGETED_DEVICE_FAMILY` 改为 1（主管建议、机主 2026-11-24 同意）。iPad 上从没测过；
  一个版本在商店里支持过 iPad 以后就不能再去掉，所以先只上 iPhone，以后要上 iPad 再改回 `1,2` 并补测、补截图。

没做（要机主决定或操作）：

- **出口合规**：`ITSAppUsesNonExemptEncryption` 仍不写进 Info.plist。应用自带标准加密算法（QUIC/TLS、端到端加密），
  不只是系统自带的加密；第一次上传后在 App Store Connect 按问卷回答，有法律含义，由机主（必要时问律师）定，定了再把对应的值写进 Info.plist。
- 2026-11-24 第一次上传成功：`0.1.0`（构建号 1，96e84ec），`flutter build ipa` 归档后用 `xcodebuild -exportArchive -allowProvisioningUpdates`
  （导出选项 method `app-store-connect`、destination `upload`）导出并上传。下一次上传前先把 `pubspec.yaml` 的构建号改大（`0.1.0+2`）。
  上传时的提醒：2027 年 4 月起必须用 iOS 27 SDK（Xcode 27）构建，现在是 iOS 26.2 SDK。启动画面还是 Flutter 的默认占位图。
- 2026-11-24 第二次上传：`1.0.0`（构建号 2，成员模型第二版，5513805 之后）。App Store Connect 里建的商店版本是 1.0，构建的版本号必须一致，
  所以从 0.1.0 改为 1.0.0（`pubspec.yaml`）。构建号 1（0.1.0，旧成员模型）停在"缺少出口合规证明"，不再使用。
  用 `flutter build ipa --export-options-plist`（destination `upload`）时上传成功后 Flutter 会因本地没有 `build/ios/ipa/` 报错退出，以 Xcode 分发日志里的 "Upload succeeded" 为准。下一次上传前把构建号改成 3。
- 第一次导出 App Store 包时 Xcode 会在开发者账号里建分发证书和描述文件（自动签名），推送环境自动切到正式（`aps-environment` = production），
  服务端要能发往正式的 APNs。

## 分享扩展（第 5 步，2026-11-20）

结论：在任何应用里点"分享 → FerryBeam"，FerryBeam 自己打开，弹出和 Android 上一样的"发送给 Mac？"（多台设备时是选设备），
点"发送"就发出。照片 / 视频（可多张）、任意文件、文字、网址都支持。iOS 26.3 模拟器上从"照片""文件"、Safari 和一个分享文字的应用
实测通过，对端是命令行端，文件哈希一致。真机还没装过（签名见下）。

### 用户看到的流程

1. 在"照片"里选一张或几张，点分享，在应用一栏点 FerryBeam（第一次可能要在"更多"里找到它）。
2. 分享面板上出现一张小卡片"正在准备…"（复制通常不到一秒，大视频从"照片"导出时会久一些，可以点"取消"）。
3. FerryBeam 打开，弹出"发送给"Mac"？"并列出要发的内容；有多台设备时是选择"所有设备"或其中一台（默认上次选的）。点"发送"。
4. 点"取消"就什么都不发，复制的副本随即删掉。

如果 FerryBeam 没能被自动打开（见下文"打开主应用"），卡片改为"已准备好 · 打开 FerryBeam 就能发送。"，点"好"关掉；
之后用户自己打开 FerryBeam 时同样弹出第 3 步的对话框。还没配对过任何设备时，FerryBeam 打开后提示"还没有其他设备"，副本删掉。

### 技术方案

```
ios/ShareExtension/
  ShareViewController.swift   扩展的全部界面和逻辑（UIKit，无故事板）：取内容 → 写进共享容器 → 打开主应用
  ShareBox.swift              共享容器的布局和清单格式；同时编进扩展和 Runner
  Info.plist                  激活规则、FBAppGroup、FBURLScheme
  ShareExtension.entitlements App Group
  en.lproj / zh-Hans.lproj    Localizable.strings（卡片上的几句话）
ios/Runner/SharedItems.swift  主应用：从共享容器取走内容，文件移进 outbox，交给 Dart
ios/Runner/Runner.entitlements  App Group（推送那边会在同一文件加 aps-environment）
```

- **扩展里不加载 Rust 核心库**，只做交接：扩展内存上限约 120 MB、启动要快，而且文件要由主应用在对方下载完之前一直提供。
  实测 1 GB 文件：扩展从启动到打开主应用约 6 秒（含点选），`phys_footprint` 峰值 45 MB。
- **共享容器**（App Group `group.app.ferrybeam`，dev 风味 `group.app.ferrybeam.dev`）里的布局：
  `ShareInbox/pending/<id>/` 是扩展正在写的，`ShareInbox/ready/<id>/` 是写完的（`share.json` 清单 + 每个文件一个子目录 `<n>/<原名>`）。
  写完后整个目录一次改名进 `ready/`，主应用永远看不到写了一半的分享。
- **取内容**（每个附件按这个顺序）：图片 / 视频 → 原始文件（HEIC 仍是 HEIC）；文件网址 → 文件；网页网址 → 网址文字；
  纯文字 → 文字（但带文件名的纯文字，例如"文件"里的 .txt，当作文件）；其他 → 文件。
  有文件时文字丢掉（多半是配文），与 Android 相同。只在内存里的图片（如编辑过的截图）取其数据写成文件。
- **大文件**：`FileManager.copyItem`，在 APFS 上是克隆（不读数据、几乎瞬间），跨卷时分块复制，不整个读进内存。
- **主应用取走**：FerryBeam 每次回到前台（`didBecomeActive`）和 Dart 第一次问（`takeInitialShare`）时看 `ready/`：
  文件移进 `Library/Caches/outbox/<n>/<原名>`（同一卷，是改名），然后删掉条目。之后与 Android 的分享完全同一条路：
  `shell.dart` 的 `_onShare` → `sendFromOutside(confirm: true)`，用户取消时 `_discardShareCopies` 删掉副本，
  发出后核心库把文件移进 `files/sent/`，剩下的空目录由 `outbox.dart` 在下次启动时清掉（一小时规则）。
  主应用还删掉 `pending/` 里一小时以上没动过的条目（扩展复制到一半被系统结束时留下的）。共享容器里不长期留任何东西。
- **打开主应用**：扩展先在自己窗口的场景上调 `UIWindowScene.open(url)`（`ferrybeam://share`，dev 风味 `ferrybeam-dev://share`）。
  依据：本机 iOS 26.2 SDK 头文件里 `UIScene.openURL:options:completionHandler:` 没有标"扩展不可用"（`UIApplication.sharedApplication`
  标了 `NS_EXTENSION_UNAVAILABLE_IOS`）；iOS 26.3 模拟器上实测它返回成功并打开了 FerryBeam。苹果文档写明的
  `NSExtensionContext.open` 只给 Today 小组件等用，实测在分享扩展里返回失败，保留为第二次尝试。
  **没有用**沿响应链找 `UIApplication` 再 `open` 的做法：那是绕过限制，审核有被拒的风险。两次都失败就显示"已准备好"卡片。
  网址不带任何数据（内容都在共享容器里），所以别的应用或网页用这个网址打开 FerryBeam 也只是打开它；
  `Info.plist` 设了 `FlutterDeepLinkingEnabled = false`，Flutter 不会把网址当成页面路由。
- **为什么不在扩展里选设备**：那要把设备列表同步进共享容器，扩展里另做一套选择界面；既然能打开主应用，就复用现有的确认对话框，
  与 Android 一致，也只有一处要维护。

### 没把握 / 没做

- **真机上 `UIWindowScene.open` 能否打开主应用没验证**（只在模拟器上）。不能时用户会看到"已准备好"卡片，流程仍走得通，只是多一步。
  也没有更早的 iOS 版本（部署目标是 15）的模拟器可测。审核是否接受这个调用没有把握，属于公开接口，风险比响应链低。
- 一次分享多于 100 个附件时系统不显示 FerryBeam（激活规则上限 100）。
- 分享进来的文件在 FerryBeam 打开前不受大小限制（以后的免费档文件大小限制由发送流程执行，不在扩展里）。
- 用户从没打开过 FerryBeam、或者 FerryBeam 没被打开时，`ready/` 里的内容一直留着，等下次打开 FerryBeam 时弹出。没有过期删除。

### 签名（需要机主做）

加了 App Group 之后，现有通配描述文件"iOS Team Provisioning Profile: *"不够用，**真机包在机主做完下面的事之前签不了名**
（模拟器不受影响）。本机 `flutter build ios --release` 报 "No Accounts"：这台 Mac 的 Xcode 没登录 Apple 账号，自动签名没法替我们注册。
任选一种：

1. 在 Xcode → Settings → Accounts 登录团队 365SB2575S 的 Apple 账号，然后在 `app/` 下运行一次
   `flutter build ios --release` 和 `flutter build ios --release --flavor dev`（或在 Xcode 里各构建一次 Runner / dev 方案），
   自动签名会注册下面的 App ID 和 App Group 并生成描述文件；
2. 或在 developer.apple.com 手动建：App ID `app.ferrybeam`、`app.ferrybeam.ShareExtension`、`app.ferrybeam.dev`、
   `app.ferrybeam.dev.ShareExtension`（都勾 App Groups），App Group `group.app.ferrybeam`、`group.app.ferrybeam.dev`，
   把正式的两个 App ID 关联到 `group.app.ferrybeam`、dev 的两个关联到 `group.app.ferrybeam.dev`；再把 iPhone 加进描述文件。
   推送那边的 `app.ferrybeam.NotificationService` / `app.ferrybeam.dev.NotificationService` 可以同时建。

改用显式 App ID 后，钥匙串访问组 `365SB2575S.app.ferrybeam` 不变，已有数据不受影响（发布前也不做兼容）。

## 后台推送与通知服务扩展（第 4 步，2026-11-20）

目标：iPhone 上的 FerryBeam 被挂起或没在运行时，别的设备发来的内容也有通知，并尽量写明"设备名：文字开头"。

### 怎么工作

1. **登记**：节点启动后，`lib/platform/ios_push.dart` 向 Swift 要 APNs 令牌（`PushSupport.swift`，`registerForRemoteNotifications`，
   不问用户），交给核心库 `set_push_token(PushRegistration::apns(令牌, Bundle ID, 是否开发环境))`，核心库随登记发给服务端。
   开发 / 正式环境看包里 `embedded.mobileprovision` 的 `aps-environment`（App Store 包没有描述文件，算正式环境；模拟器算开发环境）。
2. **服务端**：对方投递信封后，服务端给 APNs 发一条 `mail` 提醒推送（`mutable-content`，提示文字只是应用里的字符串键
   `notify.hidden`，即"收到新内容"），信封不超过 2250 字节时原样内嵌在推送里（`p`）。唤醒请求发后台推送（`wake`）。见 `docs/server.md` 3.1。
3. **通知服务扩展**（`ios/NotificationService/`）：收到 `mail` 推送后，用主应用存在共享钥匙串里的开信封密钥解开内嵌的信封，
   逐条校验消息签名，只认发送方是已知成员的消息，按应用自己的通知的写法改成"标题 = 设备名，正文 = 文字（超过 300 字截断）/
   文件名 / N 条新消息"，点通知打开对应的对话。其他情况一律保留通用的"收到新内容"：信封太大没内嵌、钥匙串读不到
   （重启后还没解锁过、应用从没启动过）、发送方不认识、解不开、只有成员变更或撤回。从不显示错误或技术词。
4. **回到应用**：推送只用于提醒和唤醒，扩展不保存任何东西；应用回到前台后照常同步（读信箱、直连），消息照常出现。
   后台推送 `wake` 到达时（应用被挂起时会被短暂唤醒）调 `NetworkWatcher.poke()` 让核心库立即重查连接，20 秒后交还。

### 方案取舍：扩展里不放 Rust 核心库

扩展的内存上限约 24 MB、时限约 30 秒。完整的核心库（iroh、SQLite、tokio）放进扩展风险高，而且要么链接 Flutter 插件的动态框架
（会连带 Flutter.framework），要么另起一套 cargo 构建（iOS 上要锁 libc，构建时间和磁盘再翻一倍）。扩展真正需要的只是
"解一个信封 + 验签名"，所以用 CryptoKit 在 Swift 里重写了这一小块（`EnvelopeOpener.swift`，约 250 行，含一个只支持单块输入的
BLAKE3 derive_key 和只读需要字段的 protobuf 解析）。两份实现靠固定样本保持一致：核心库测试写出并检查
`crates/ferrybeam-core/tests/data/envelope-v3.json`（信封格式一变 `envelope_fixture_still_opens` 就失败），
`ios/NotificationService/check/check_opener.sh` 在 Mac 上用同一个样本检查 Swift 实现（解密、伪造签名被丢弃、篡改被拒、措辞）。

**扩展拿到的密钥**：核心库新增的 `envelope_open_key()`（X25519 私钥，用来解密发给本机的信封）。它同时就是 Ed25519 签名用的私有标量，**可以以本机名义签名，敏感程度等同设备私钥**，所以保护级别与身份密钥相同，绝不能放进共享容器文件、UserDefaults 或日志（独立审查者 2026-11-20 指出原说法有误）。
和其他成员的名字、本机 ID 一起放在一个钥匙串项里（`NotificationKeyStore.swift`，两个 target 共用）：访问组是 App Group
（`group.app.ferrybeam` / `group.app.ferrybeam.dev`，App Group 本身就是钥匙串访问组，不需要另加 `keychain-access-groups`），
`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`、不同步。主应用自己的身份 KEK 仍在原来的 `<团队>.<Bundle ID>` 访问组，没动。

### 已知的不足（没做）

- **大于 2250 字节的信封**（长文字、一次发很多条）不内嵌，扩展只显示"收到新内容"。要显示内容，扩展得自己签名请求去读信箱
  （又一份签名代码，还要处理与主应用同时读信箱），没做。
- **只有成员变更或撤回的信封**也会弹一条"收到新内容"：扩展不能把通知吞掉，除非向苹果申请
  `com.apple.developer.usernotifications.filtering` 权限（要填申请表）。这类信封很少（配对、改名、移除、"从所有设备删除"时对离线的 iPhone）。
  另一个办法是让服务端对这类信封不推送，但服务端看不到内容，要发送方在投递时标记，改协议，没做。
- **通知权限**：有了另一台设备时就问（机主 2026-11-20 定，`ios_push.dart`）。用户拒绝的话推送照样发，系统不显示。
  要不要在别的时机（例如第一次配对成功后）就问，请主管决定。
- 应用被用户从多任务里划掉后，后台推送 `wake` 不会唤醒它（系统规定）；`mail` 提醒不受影响。

### 验证情况

| 项目 | 结果 |
|---|---|
| Swift 解密与措辞对照核心库样本（`check_opener.sh`，Mac） | 通过：3 条消息解开，伪造签名的被丢弃，篡改任一字节被拒，长文本截断、多条、对话目标都对 |
| 模拟器（iOS 26.3，dev 风味带测试钩子）：主应用把密钥写进 App Group 钥匙串 | 通过：钥匙串里出现 `agrp=group.app.ferrybeam.dev` 的项，配对后名字更新 |
| 模拟器：与命令行端配对后，用核心库给这台模拟器封装的真实信封，在应用进程里走"读钥匙串 → 解信封 → 措辞" | 通过：标题"MacCLI"、正文为发送的文字；没有 `p`、篡改、发送方不对三种都回落为通用文字（临时代码，测完已删） |
| 模拟器拿到 APNs 令牌 | 通过：160 个十六进制字符，开发环境，topic `app.ferrybeam.dev` |
| 模拟器上 `xcrun simctl push` 触发扩展 | **做不到**：Xcode 26 的 `simctl push` 由 CoreSimulatorBridge 直接把通知加进通知中心，不经过 apsd，扩展不会被调用（日志可见）。要在模拟器上看扩展真的改写通知，需要用 `.p8` 从 APNs 开发环境真推一条到模拟器的令牌 |
| 真机 | **签不了名**：加了 App Group 和推送后，现有通配描述文件不够用，而这台 Mac 的 Xcode 没登录 Apple 账号，自动签名没法注册显式 App ID（`No Accounts`） |
| 服务端对真实 APNs | 没有 `.p8`，只对模拟的 Apple HTTP/2 服务端测过 |

### 机主要做的事

1. **Xcode 登录开发者账号**：Xcode → Settings → Accounts → "+" → Apple Account，登录团队 365SB2575S 所在的账号。
   之后用 `-allowProvisioningUpdates` 构建（或在 Xcode 里打开 `ios/Runner.xcworkspace` 构建一次），Xcode 会自动在开发者网站注册
   `app.ferrybeam`、`app.ferrybeam.NotificationService`、`app.ferrybeam.dev`、`app.ferrybeam.dev.NotificationService` 四个显式 App ID、
   两个 App Group（`group.app.ferrybeam`、`group.app.ferrybeam.dev`），打开 Push Notifications 能力并生成描述文件。
   （不想让 Xcode 自动做，也可以在开发者网站手动建这些，再下载描述文件。）
2. **创建 APNs 密钥 `.p8`** 并配置到服务端：步骤见 `docs/server.md` 3.1"机主要做的事"。
3. 两件都做完后，真机验证（只装 dev 风味）：dev 包与 Mac 配对 → 关掉 iPhone 上的 FerryBeam（或锁屏等它被挂起）→
   Mac 发一句话 → iPhone 应弹出"Mac 的名字：那句话"；发一个 3 KB 以上的长文字 → 应弹出"收到新内容"；打开应用后两条都在。
   dev 包登记的是开发环境（`apns-sandbox`），服务端会发往 `api.sandbox.push.apple.com`。

## 没有局域网自动发现时的影响（供取舍时参考）

- 设备能上网：不受影响，设备经中转交换地址（含局域网地址），同一 Wi-Fi 下仍走局域网直连（前提是用户允许了"本地网络"）。
- 不能上网、首次配对：不受影响，配对码里带着直连地址。
- 不能上网、配对后对方地址没变：不受影响，设备记得上次的地址。
- 不能上网、配对后对方地址变了：连不上。补救办法是提供"扫码重新连接"的入口，目前没有这个功能。

## 蓝牙：现状与还没做的验证

契约见 `docs/ble-design.md` 第 3.1、6 节；行为对照 Android 的 `BleLink.kt` 和 Windows 的 `ble_link.cpp`。

### 1. 已经做完的（2026-11-19，212ae33，Mac 开发机）

- `app/ios/Runner/BleLink.swift` 和 `app/macos/Runner/BleLink.swift` 已加进各自工程的 Runner target，通道 `app.ferrybeam/ble` 已注册
  （iOS 在 `AppDelegate.swift`，macOS 在 `MainFlutterWindow.swift`）。注册本身不碰蓝牙、不弹框；只有 Dart 调 `requestPermission`
  （或已授权后 `start`）时才创建 CoreBluetooth 对象。
- 两份 Swift 文件内容完全相同（用 `#if os(iOS)` 区分 `import Flutter` / `import FlutterMacOS`）。**以后改一份就复制到另一份**，用 `cmp` 核对。
- `Info.plist`：两个平台都加了 `NSBluetoothAlwaysUsageDescription`（中英文在各自的 `InfoPlist.strings`）；
  缺了这条说明，应用在第一次创建蓝牙对象时会被系统直接终止。
  **iOS 不声明蓝牙后台模式**（2026-11-20 去掉 `bluetooth-central`、`bluetooth-peripheral`，机主决定）：iPhone 上蓝牙只在 FerryBeam 在前台时可用，
  被挂起后系统停掉广播和扫描。原因：声明它时，挂起的 iPhone 约每分钟被 Mac 的蓝牙连接叫醒一次（Mac 认为它离线就去连），很费电；
  后台收消息改靠推送。代价：两台都没网、iPhone 锁屏时，要打开 FerryBeam 才能经蓝牙收到东西。
  部署目标是 iOS 15，不需要旧的 `NSBluetoothPeripheralUsageDescription`。
- iOS、macOS 正式包编译通过，`BleLink.swift` 没有警告（主管运行）。
- 独立审查（Opus，没参与实现）对照契约查出 4 处并已改：发起方的链路意外断开不该退避 30 秒（改为立即重新扫描）、
  发起方名额只该数发起方链路、被连接方缺 8 条上限、重置后紧接 `start` 时旧服务的 `didAdd` 会被当成新的。
- `start` 的 `scan` 参数（只广播不扫描，省电用）已实现（e674896）；重新扫描的定时器在 `scan` 为 false 时不再开扫。真机上没测过。
  Android 上已发现这个参数实际不起作用（`start` 每次都上报"蓝牙可用"，核心库随即回到一直扫描）；这份 Swift 代码读起来有同样的行为，
  没有实测，修复在核心库进行中（`docs/ble-design.md` 7.5 第 3 项）。

以后要记得的两点：

- macOS 端目前**没有开沙盒**（见两个 `.entitlements` 里的注释），所以不需要 `com.apple.security.device.bluetooth`；
  以后若开沙盒，必须加上这一项，否则蓝牙不可用。Hardened Runtime 不需要为蓝牙加例外。
- 上架时：只有推送用的后台模式 `remote-notification`，没有蓝牙后台模式。

### 2. 真机上测过的（主管实测，Mac 联网 ↔ iPhone 16 飞行模式、开蓝牙，两台事先已配对）

- 两个方向的链路都建起来，块大小都是 509。
- iPhone 断网约 1 分钟后，会话从中转换到蓝牙（日志 `path=direct addr=ble`，往返时间约 224 ms；那时蓝牙还被算作直连，
  96c3e95 之后会报成蓝牙），iPhone → Mac 的文字收到。
- 装上审查修正后的包再测：iPhone → Mac 2.4 MB 照片用了 152 秒（约 16 KB/s）；
  Mac → iPhone 文字和 1.8 MB 文件用了 107 秒（约 17 KB/s）。都完整，没有中断。
- 速度只有 Android ↔ Windows 那一对的三分之一左右，**原因未查**（iPhone 侧日志没看）。可以先对照下面"没把握之处"第 4 条：
  发送回调不来、一直走 0.5 秒兜底时就会很慢。这只是一个排查方向，没有证实。

过程中看到、没查的：

- 装新包后 iPhone 上的应用没在运行时，Mac 每约 30 秒连上一个"有我们服务 UUID 的广播者"、却发现不到服务
  （`connection failed: no FerryBeam service`），疑为 macOS 缓存的旧广播。
- 开发签名的包装完第一次打开要联网核验证书，所以要先联网打开一次，再开飞行模式。
- 审查者指出：iPhone 在后台时重新扫描等计时器不运行，被跳过的对端要到回到前台才会再连（下面"没把握之处"第 9 条）。

### 3. 还没做的验证

日志都以 `FerryBeam: ble:` 开头，只记状态变化（链路编号、阶段、`maxChunk`），不记数据内容。
iPhone 上用 Console.app 连手机看，Mac 上 `log stream --predicate 'eventMessage CONTAINS "FerryBeam: ble"'`。

| # | 验证项 | 状态 |
|---|---|---|
| 1 | 编译没有警告（特别是 "nearly matches optional requirement"：委托方法签名写错只出这条警告，回调永远不来） | 做过，无警告 |
| 2 | 权限：新装后 `permission` 返回 `needed`，首次启动不弹框；打开"添加设备"页时弹系统框；允许后链路能起来；拒绝后返回 `denied`、以后不再弹；iOS 上在系统设置里撤销权限后重开应用不弹框、蓝牙静默不可用 | 上面的实测里链路建起来了，可见"允许"这条路是通的；其余各点没有记录 |
| 3 | **经蓝牙配对**（两边都没有网络时扫码配对） | 没做（上面的实测用的是事先配对好的设备） |
| 4 | 与 Android（Pixel 8）互连，两个方向都要看到：两边都关 Wi-Fi、开蓝牙，日志里先后出现 `link N up (central, chunk …)` 和 `link M up (peripheral, chunk …)`；扫码配对 → 双向文字 → 双向约 1 MB 的文件 → 关掉再打开一边的蓝牙后还能发。记下两种角色的 `maxChunk` 和 1 MB 文件用时。只出现一个方向时，把另一台的蓝牙临时关掉再开，确认两个方向各自都能独立完成 | 没做 |
| 5 | Mac 与 Android、Mac 与 Windows：至少"配对 + 双向文字 + 双向一个文件" | 没做 |
| 6 | Mac 与 iPhone | 双向文字、双向文件做过（第 2 节）；配对没做 |
| 7 | 蓝牙开关：传输中关掉 iPhone / Mac 的蓝牙，日志应先逐条 `lost (…, adapter)` 再 `adapter unavailable`；打开后自动 `adapter available`、重新广播和扫描，链路回来后续传完成 | 没做 |
| 8 | 陌生设备：一台没配对过的 FerryBeam 在附近时，链路建起后约 10 秒被核心库断开，日志有 `disconnect requested (ban)`，之后 10 分钟内不再反复连它（对方换地址的情况除外） | 没做 |
| 9 | 后台（iPhone）：已和 Pixel 建好链路后锁屏 / 切到后台，从 Pixel 发文字，iPhone 应能收到；先让 iPhone 进后台、再让 Pixel 进入范围（iPhone 在后台的广播 Android 看不到，只能靠 iPhone 在后台扫描去连，记录能否连上、多久连上）；回到前台后链路与传输照常 | 没做 |
| 10 | 热重启：调试时 Dart 热重启会先调 `reset`，旧链路不应再出现在新节点里（日志有 `reset (N links … forgotten)`） | 没有记录 |
| 11 | `scan:false`（只广播）在真机上：另一台按窗口扫描时能否找到它，省电效果 | 没做 |

### 4. 没把握之处（写代码时留下的，逐条核对）

已有结论的：第 5、6 条在 Mac ↔ iPhone 上两个方向的块大小都是 509，苹果设备之间没有问题，对端是 Android / Windows 时还没看；
第 2 条"允许"时能返回，"不允许"没试。其余都还没核对。

1. **`CBPeripheralManagerOptionShowPowerAlertKey` 在 macOS 上是否可用**。我认为两个平台都有；若 macOS 报"不可用"，
   把 `makePeripheral()` 里的 options 改成 `nil`（macOS 本来也不弹"打开蓝牙"的提示）。
2. **`requestPermission` 的回答时机**：代码在 `centralManagerDidUpdateState` 里、`CBManager.authorization` 不再是
   `notDetermined` 时回答。若用户作答后系统没有再回调一次状态，`requestPermission` 会一直不返回——要实测"允许""不允许"两种情况都能返回。
3. **被连接方收写入时不调用 `respond(to:withResult:)`**：RX 只声明了"不要响应的写"，这种写不需要回答。若某个对端误用了
   "要响应的写"，它会等 30 秒超时断开；我们自己的三端都用不要响应的写，不受影响。如果实测发现系统要求回答，再改。
4. **`canSendWriteWithoutResponse` / `peripheralIsReady(toSendWriteWithoutResponse:)`**：有报告说某些系统版本上这个回调不来。
   代码加了兜底：队列卡住 0.5 秒没有进展就强行写一块（可能丢，QUIC 会重传）。实测时看大文件速度是否正常，
   若日志正常但速度只有每秒几 KB，说明一直在走兜底，要查回调为什么不来。
5. **被连接方的 `maxChunk`**：订阅时读 `central.maximumUpdateValueLength`，若还是 20 就最多等 1 秒（与 Windows 一样）。
   如果对端是 Android 且先协商了 517，这里应直接拿到较大的值；若总是 20，传输会很慢，需要查 MTU 交换的时序。
6. **发起方的 MTU**：苹果不能主动请求 MTU，系统在连接后自己协商。代码在订阅成功后读
   `maximumWriteValueLength(for: .withoutResponse)`。若这时协商还没完成，`maxChunk` 会偏小（只影响速度）。
7. **扫描不允许重复上报**（`AllowDuplicates = false`，后台本来也会被合并）：被跳过的广播者（退避中、链路已满）要等扫描重启才会
   再次上报，所以每 15 秒在需要时重启一次扫描。退避结束后重新连上可能要多等最多 15 秒。
8. **我们重置后对端看到的情况**：`reset` 会 `removeAllServices()`。苹果的发起方会收到 `didModifyServices` 并断开；Android 的
   发起方依赖系统的"服务已变更"通知，可能还挂着一条收不到数据的旧链路，要等它自己的核心库超时断开。
9. **苹果设备之间的后台互连**（两台都在后台）是否可行没有把握，第一版不保证。
10. **广播里是否真的不带名字**：我们没有传 `CBAdvertisementDataLocalNameKey`。用 Android 上的 nRF Connect 看一下 iPhone 和 Mac
    的广播与扫描响应里有没有设备名；若 macOS 自己加了名字，记下来交给主管决定（契约要求不带任何设备标识）。
11. **`ban` 的效果**：按 CoreBluetooth 给的 `identifier` 记（每个应用看到的都是系统分配的随机 UUID）；对端换地址后会被当成新设备，
    与契约"尽力而为"一致。同一台对端在两种角色下的 `identifier` 可能相同，禁连对两种角色一起生效，这是有意的。
