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
  暴露面更小；旧版本放在 `Documents` 里的文件不管（没有真实用户）。导出走"存储到文件"，不受影响。
- **发送的文件**：选好的文件仍先复制到 `Library/Caches/outbox/<n>/`，然后交给核心库 `send_files_moving` 移进
  `files/sent/`，按相对位置记录；Caches 被系统清理不再影响已发出的文件。`lib/state/outbox.dart` 仍保留，用来清掉空目录和旧版本留下的副本。
- **发送文件**：点"+"弹出系统菜单"照片 / 文件"，分别打开 `PHPickerViewController`（不需要相册权限）和
  `UIDocumentPickerViewController`。选中的文件复制到 `Library/Caches/outbox/<n>/`（与 Android 的 `cache/outbox` 同一做法），
  因为核心库要按路径在对方下载完之前一直提供这个文件。**已知限制**：存储紧张时 iOS 可能在应用没运行时清理 Caches，
  很久以前发出、对方一直没下载的文件之后就取不到了。
  **清理**（`lib/state/outbox.dart`，安全审查后）：本机删除条目时立即删掉它的副本；"作为新设备重新开始"时清空 outbox；
  每次启动读完整时间线，删掉没有任何条目指向、且一小时内没改动过的副本（别的设备删掉的条目在这里清；一小时是给
  刚选好、还在准备发送的文件留的余量）。**不**在"现有成员都下载完"时删：以后加入的设备可能还要。
  Android 有同样的问题（分享进来的文件在 `cache/outbox/<n>/`，用"+"选的文件被 file_selector 复制到 `cache/<uuid>/`，
  都从不清理），没有改。
- **后台**：进入后台时 `beginBackgroundTask` 申请时间（约 30 秒）；有传输时一直持有到传完或时间用完，
  没有传输时 5 秒后（让刚发的文字同步完）就交还。时间用完后系统挂起应用，`.fbpart` 留着，回到前台时
  `NetworkWatcher.poke()` 让核心库重查连接，下载自动续传。更长的后台传输需要别的机制（`BGContinuedProcessingTask` 等），没有做。
- **通知**：只在应用不在前台时发（与其他平台一致），第一次需要发时才请求权限。所有通知属于同一个类别，带
  `hiddenPreviewsBodyPlaceholder`（"收到新内容" / "New item"）：用户在系统里设了不显示预览时，锁屏上只显示这句，
  不露出文件名或文字内容。不加应用自己的开关。应用被挂起后不会再有通知，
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

## 应用更新后数据容器路径会变（安全审查 A，已实测，待修）

实测（17:20）：用 `devicectl device install` 把新构建的 dev 包装在旧包上，数据容器从
`/var/mobile/Containers/Data/Application/5D296BC6-…` 变成 `…/7B010042-…`，里面的数据原样搬过去（身份、数据库都在）。
iOS 每次更新应用都可能这样，苹果也说明不要保存容器内的绝对路径。

受影响的是核心库数据库里存的绝对路径：设置里的下载目录（默认是 `Documents` 的绝对路径）、本机发出文件的源路径
（outbox 副本）、下载中条目的目标路径和 `.fbpart`、已完成条目的保存位置。更新后的推断后果（没有逐项实测）：下载写到不存在的旧目录而失败；
本机发出、别人还没下载的文件变成"源文件不可用"；更新前没下完的文件不能续传。`--data-dir` 每次启动都重新传入，不受影响。

已做：`lib/state/outbox.dart` 把旧容器前缀的路径认作当前容器里的同一位置，否则更新后的启动清理会删掉仍被引用的副本。

建议的修法（需要核心库改动，等主管确认）：核心库加一个启动配置"可迁移的根目录"（iOS 传 `NSHomeDirectory()`）。核心库把它存进
数据库；启动时如果和上次存的不同，在一个事务里把所有路径字段里的旧根前缀换成新根（`/private/var` 与 `/var` 视为相同），
再开始任何传输，然后记下新根。其他平台不传，不受影响。应用层只需在 `nodeEnvironment` 里多返回一个值、桥接层透传。

**决定（2026-11-16）**：上面的改写前缀方案暂不做。这个问题将由"收到的文件存应用内部"这项新工作一并解决
（核心库改为按相对数据目录的位置记录路径），暂不单独修补。
**现状**：核心库按相对位置记录内部文件（design.md 14.3），应用已改为把收到和要发的文件都放进内部；
更新后路径是否仍然正确需要在真机上再做一次"装新包覆盖旧包"验证（由主管安排）。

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
4. 后台推送与通知服务扩展；服务端增加 APNs。
5. 分享扩展（需要 App Group，现有的通配描述文件不支持，要建显式 App ID）。
6. 上架所需的隐私说明与审核材料（包括出口合规声明 `ITSAppUsesNonExemptEncryption`，没有替公司填）。

## 没有局域网自动发现时的影响（供取舍时参考）

- 设备能上网：不受影响，设备经中转交换地址（含局域网地址），同一 Wi-Fi 下仍走局域网直连（前提是用户允许了"本地网络"）。
- 不能上网、首次配对：不受影响，配对码里带着直连地址。
- 不能上网、配对后对方地址没变：不受影响，设备记得上次的地址。
- 不能上网、配对后对方地址变了：连不上。补救办法是提供"扫码重新连接"的入口，目前没有这个功能。
