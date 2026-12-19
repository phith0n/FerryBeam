# iOS 端

状态（2026-11-16，分支 `ios`）：第 1–3 步的前台部分已完成。应用能在 iPhone 上构建、安装、运行，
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
- **"本地网络"权限**：`NSLocalNetworkUsageDescription` 已写（中英文，与 macOS 同一句话）。系统在应用第一次连局域网地址时弹框。
  用户拒绝后同一 Wi-Fi 下也只能走中转。"在弹框之前先用一句话说明为什么"的引导**还没做**（第 3 步的剩余部分）。
- **私钥**：数据保护钥匙串，随机 32 字节 KEK，`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不同步 iCloud，
  显式指定本应用的访问组 `<团队 ID>.<Bundle ID>`。与 macOS 不共用代码，理由写在 `ios/Runner/KeyVault.swift` 开头：
  macOS 那套检查针对的是同一用户的程序都能打开的文件钥匙串（访问列表、分区、禁止弹框），iOS 只有数据保护钥匙串，
  应用之间的隔离由系统按访问组强制，项上没有访问列表和分区可查。拿不到 KEK 时拒绝启动（`keychain_unavailable`），
  KEK 打不开身份文件时报 `identity_key_mismatch`，启动页行为与 macOS 相同，文案换成"这台 iPhone"。
- **数据目录不进备份**（`isExcludedFromBackup`）：KEK 是 `…ThisDeviceOnly`，不会跟着备份到新手机；如果身份文件进了备份，
  换新手机后会落到 `identity_key_mismatch` 启动页。不备份时新手机直接作为新设备开始。收到的文件（`Documents`）照常备份。
- **收到的文件**直接放在 `Documents`，"文件"App 里显示为"我的 iPhone › FerryBeam"（`UIFileSharingEnabled` +
  `LSSupportsOpeningDocumentsInPlace`）。正在下载的 `.fbpart` 也会出现在这里，下载完成后改名。
- **发送文件**：点"+"弹出系统菜单"照片 / 文件"，分别打开 `PHPickerViewController`（不需要相册权限）和
  `UIDocumentPickerViewController`。选中的文件复制到 `Library/Caches/outbox/<n>/`（与 Android 的 `cache/outbox` 同一做法），
  因为核心库要按路径在对方下载完之前一直提供这个文件。**已知限制**：存储紧张时 iOS 可能在应用没运行时清理 Caches，
  很久以前发出、对方一直没下载的文件之后就取不到了；outbox 也不会自动清理。
- **后台**：进入后台时 `beginBackgroundTask` 申请时间（约 30 秒）；有传输时一直持有到传完或时间用完，
  没有传输时 5 秒后（让刚发的文字同步完）就交还。时间用完后系统挂起应用，`.fbpart` 留着，回到前台时
  `NetworkWatcher.poke()` 让核心库重查连接，下载自动续传。更长的后台传输需要别的机制（`BGContinuedProcessingTask` 等），没有做。
- **通知**：只在应用不在前台时发（与其他平台一致），第一次需要发时才请求权限。应用被挂起后不会再有通知，
  后台收文字要等第 4 步（APNs）。
- **设备名**：`UIDevice.current.name`。iOS 16 起没有特殊权限时只返回"iPhone"，所以默认设备名就是"iPhone"。
- **签名**：自动签名，团队 365SB2575S，Xcode 选用现有的"iOS Team Provisioning Profile: *"。开发描述文件签的包一定带
  `get-task-allow`（允许挂调试器），Xcode 不允许在开发描述文件下去掉它；真正分发时用的分发描述文件本身不带。
- **带测试钩子的包是 `dev` 风味**：Bundle ID `app.ferrybeam.dev`、显示名"FerryBeam Dev"，独立的数据容器和钥匙串访问组；
  带钩子却不是 `dev` 风味的包一启动就退出。`dev` 风味在前台时关掉自动锁屏（`isIdleTimerDisabled`），免得慢速测试传输中途被挂起；正式包不这样做。

## 依赖问题（已绕过，需要上游修）

libc 0.2.190 起把 `in6_ifreq`、`RTM_*`、`RTAX_*` 等声明限定为仅 macOS，iroh 依赖的 `netdev` 0.46.3 和 `netwatch` 0.19.3
因此在 iOS 上编不过。桥接层的 `app/rust/Cargo.toml` 显式依赖 `libc = "=0.2.189"`，mio 因此停在 1.2.4（mio 1.2.5 要求 libc ≥ 0.2.190），
`cargo update` 不会把它们冲掉。上游：netdev 的修复 shellrow/netdev#192、#195 还没发版；netwatch 主线也还在用这些常量。
**解除条件**：netdev 与 netwatch 发布修复版本、iroh 跟进之后删掉这一行（详见 `docs/app-toolchain.md` #45）。
根工作区（核心库、命令行端、服务端）的 `Cargo.lock` 没动，那里不编 iOS；核心库将来要单独为 iOS 编时会遇到同样的问题。

## 下一步（按原顺序）

1. ~~工具链最小验证~~（完成）。局域网发现的格式：见上文，iOS 先关闭 mDNS。
2. ~~前台功能~~：配对、收发文字和文件、与 Mac 互通已实测；与 Android / Windows / 命令行端互通由测试工程师的脚本验收。
3. 局域网发现接入 Bonjour 或申请组播权限；"本地网络"权限的引导。
4. 后台推送与通知服务扩展；服务端增加 APNs。
5. 分享扩展（需要 App Group，现有的通配描述文件不支持，要建显式 App ID）。
6. 上架所需的隐私说明与审核材料（包括出口合规声明 `ITSAppUsesNonExemptEncryption`，没有替公司填）。

## 没有局域网自动发现时的影响（供取舍时参考）

- 设备能上网：不受影响，设备经中转交换地址（含局域网地址），同一 Wi-Fi 下仍走局域网直连（前提是用户允许了"本地网络"）。
- 不能上网、首次配对：不受影响，配对码里带着直连地址。
- 不能上网、配对后对方地址没变：不受影响，设备记得上次的地址。
- 不能上网、配对后对方地址变了：连不上。补救办法是提供"扫码重新连接"的入口，目前没有这个功能。
