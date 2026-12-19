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
4. 后台推送与通知服务扩展；服务端增加 APNs。
5. 分享扩展（需要 App Group，现有的通配描述文件不支持，要建显式 App ID）。
6. 上架所需的隐私说明与审核材料（包括出口合规声明 `ITSAppUsesNonExemptEncryption`，没有替公司填）。

## 没有局域网自动发现时的影响（供取舍时参考）

- 设备能上网：不受影响，设备经中转交换地址（含局域网地址），同一 Wi-Fi 下仍走局域网直连（前提是用户允许了"本地网络"）。
- 不能上网、首次配对：不受影响，配对码里带着直连地址。
- 不能上网、配对后对方地址没变：不受影响，设备记得上次的地址。
- 不能上网、配对后对方地址变了：连不上。补救办法是提供"扫码重新连接"的入口，目前没有这个功能。

## 蓝牙：在 Mac 开发机上要做的事

**2026-11-19 进展（Mac 开发机）**：下面 1–3 已做（两份 Swift 加进工程、注册通道、Info.plist / 本地化 / iOS 后台模式），
iOS 与 macOS 正式包编译无警告。独立审查（Opus）对照契约查出 4 处并已改：中心侧意外断开不该退避 30 秒（改为立即重新扫描）、
发起方名额只该数发起方链路、被连接方缺 8 条上限、重置后紧接 start 时旧的 `didAdd` 会被当成新的。
真机：Mac（联网）↔ iPhone 16（飞行模式、开蓝牙）两个方向的链路都建起、块大小都是 509，iPhone 断网约 1 分钟后会话从中转换到蓝牙
（`path=direct addr=ble`，RTT 约 224 ms），iPhone → Mac 的文字收到。装上审查修正后的包再测：iPhone → Mac 2.4 MB 照片 152 秒（约 16 KB/s），
Mac → iPhone 文字和 1.8 MB 文件 107 秒（约 17 KB/s），都完整、没有中断。速度只有 Android ↔ Windows 那一对的三分之一左右，原因未查
（iPhone 侧日志没看）。第 4 节其余各条（开关蓝牙、陌生设备、后台、与 Android / Windows 互连）还没做。
另：装新包后 iPhone 上的应用没在运行时，Mac 每约 30 秒连上一个"有我们服务 UUID 的广播者"、却发现不到服务（`connection failed: no FerryBeam service`），
疑为 macOS 缓存的旧广播，没查。开发签名的包装完第一次打开要联网核验证书，所以要先联网打开再开飞行模式。审查员另指出：iPhone 在后台时重扫等计时器不运行，被跳过的对端要到回到前台才会再连（第 5 节第 9 条）。

原状态（2026-11-18，分支 `ble`）：`ios/Runner/BleLink.swift` 和 `macos/Runner/BleLink.swift` 已写好（两份内容相同，
平台差异只有 `import Flutter` / `import FlutterMacOS`），是在 Windows 上写的，**没有编译过**。契约见 `docs/ble-design.md`
第 3.1、6 节；行为对照 Android 的 `BleLink.kt` 和 Windows 的 `ble_link.cpp`。下面的事都要在 Mac 上做，做完把结果补进本节。

### 1. 加进工程

- `app/ios/Runner/BleLink.swift` 加进 iOS 工程（`ios/Runner.xcworkspace`）的 **Runner** target；
  `app/macos/Runner/BleLink.swift` 加进 macOS 工程的 **Runner** target。只勾 Runner，不勾 RunnerTests。
  dev 风味如果是同一 target 的不同构建配置就不用另加；如果是单独的 target，也要勾上。
- 两份文件必须保持一致：以后改一份就复制到另一份（可以用 `cmp` 核对）。

### 2. 注册通道（各加一处）

iOS：`app/ios/Runner/AppDelegate.swift` 的 `didInitializeImplicitFlutterEngine` 里，`PhoneIntegration.register` 那段之后加：

```swift
if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "FerryBeamBle") {
  BleLink.register(with: registrar.messenger())
}
```

macOS：`app/macos/Runner/MainFlutterWindow.swift` 的 `awakeFromNib` 里，`RegisterGeneratedPlugins(registry: flutterViewController)` 之后加：

```swift
BleLink.register(with: flutterViewController.engine.binaryMessenger)
```

注册本身不碰蓝牙、不弹框；只有 Dart 调 `requestPermission`（或已授权后 `start`）时才创建 CoreBluetooth 对象。

### 3. Info.plist、本地化文案、entitlements

**缺了 `NSBluetoothAlwaysUsageDescription`，应用在第一次创建蓝牙对象时会被系统直接终止**（iOS 和 macOS 都是），所以这一条必须先加。

iOS（`app/ios/Runner/Info.plist`）：

```xml
<key>NSBluetoothAlwaysUsageDescription</key>
<string>FerryBeam uses Bluetooth to transfer content with your other devices when no network is available.</string>
<key>UIBackgroundModes</key>
<array>
	<string>bluetooth-central</string>
	<string>bluetooth-peripheral</string>
</array>
```

部署目标是 iOS 15，不需要旧的 `NSBluetoothPeripheralUsageDescription`。

macOS（`app/macos/Runner/Info.plist`）：只加 `NSBluetoothAlwaysUsageDescription`（同一句话）。macOS 端目前**没有开沙盒**
（见两个 `.entitlements` 里的注释），所以不需要 `com.apple.security.device.bluetooth`；以后若开沙盒，必须加上这一项，
否则蓝牙不可用。Hardened Runtime 不需要为蓝牙加例外。

本地化（与现有写法一致，放进各自的 `InfoPlist.strings`；iOS 和 macOS 用同一句）：

```
// en.lproj/InfoPlist.strings
/* Shown the first time FerryBeam asks to use Bluetooth. */
"NSBluetoothAlwaysUsageDescription" = "FerryBeam uses Bluetooth to transfer content with your other devices when no network is available.";

// zh-Hans.lproj/InfoPlist.strings
/* 第一次请求蓝牙权限时显示。 */
"NSBluetoothAlwaysUsageDescription" = "没有网络时，FerryBeam 通过蓝牙与你的其他设备传输内容。";
```

上架时要注意：声明了两个蓝牙后台模式，审核会问用途，回答就是"无网络时在用户自己的设备之间传输"，并准备一段演示视频。

### 4. 编译后要验证的

日志都以 `FerryBeam: ble:` 开头，只记状态变化（链路编号、阶段、`maxChunk`），不记数据内容。
iPhone 上用 Console.app 连手机看，Mac 上 `log stream --predicate 'eventMessage CONTAINS "FerryBeam: ble"'`。

1. **编译没有警告**。特别是 "instance method ... nearly matches optional requirement ..."：CoreBluetooth 的委托方法都是可选的，
   签名写错只出这条警告，回调永远不来。有这类警告就按提示改成精确签名。
2. **权限**：新装后 `permission` 返回 `needed`，首次启动不弹框；打开"添加设备"页时弹系统框；允许后链路能起来，
   拒绝后返回 `denied`、以后不再弹。iOS 上在系统设置里撤销蓝牙权限会让系统重启应用，重开后不弹框、蓝牙静默不可用。
3. **与 Android（Pixel 8）互连，两个方向都要看到**：两边都关 Wi-Fi、开蓝牙。每台设备同时做两种角色，所以日志里应先后出现
   `link N up (central, chunk …)`（iPhone 连 Pixel）和 `link M up (peripheral, chunk …)`（Pixel 连 iPhone）。
   在这种状态下：扫码配对 → 双向各发一条文字 → 双向各发约 1 MB 的文件 → 关掉再打开一边的蓝牙后还能发。
   记下两种角色的 `maxChunk` 和 1 MB 文件用时。
   若只出现一个方向，把另一台的蓝牙临时关掉再开，看能否单独建起另一个方向；确认两个方向各自都能独立完成上述流程。
4. **Mac 与 Android、Mac 与 iPhone、Mac 与 Windows**：同第 3 条，至少做"配对 + 双向文字 + 双向一个文件"。
5. **蓝牙开关**：传输中关掉 iPhone / Mac 的蓝牙，日志里应先逐条 `lost (…, adapter)` 再 `adapter unavailable`；打开后自动
   `adapter available`、重新广播和扫描，链路回来后续传完成。
6. **陌生设备**：一台没配对过的 FerryBeam 在附近时，链路建起后约 10 秒被核心库断开，日志有 `disconnect requested (ban)`，
   之后 10 分钟内不再反复连它（对方换地址的情况除外）。
7. **后台（iPhone）**：
   - 已和 Pixel 建好链路后锁屏 / 切到后台，从 Pixel 发文字，iPhone 应能收到（应用在后台被蓝牙事件唤醒）。
   - 先让 iPhone 进后台、再让 Pixel 进入范围：iPhone 在后台的广播 Android 看不到（苹果把服务 UUID 放进只有苹果设备能看到的
     "溢出区"），只能靠 iPhone 在后台扫描去连 Pixel，会比前台慢。记录能否连上、多久连上。
   - iPhone 回到前台后链路与传输照常。
8. **热重启 / 重新进入**：调试时 Dart 热重启会先调 `reset`，旧链路不应再出现在新节点里（日志有 `reset (N links … forgotten)`）。

### 5. 没把握之处（逐条核对）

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
