# FerryBeam 应用（Flutter）说明与交接

本文描述 `app/` 的现状（第一期第二阶段：应用已接到真实核心库 `ferrybeam-core`；第一阶段的界面外壳、假后端、平台集成保留）。
工具链的坑、iroh 在两个平台上的验证证据、第二阶段 FCM 方案见 `docs/app-toolchain.md`。

文末的"交接清单"逐项标明了：**已完成并验证 / 已写未验证 / 未开始**。接手的人请先看那一节。

## 1. 工程结构

```
app/
  pubspec.yaml               依赖（每个依赖的选型理由见第 6 节）
  l10n.yaml                  gen-l10n 配置（输出类 L10n，输出到 lib/l10n/gen）
  flutter_rust_bridge.yaml   FRB 代码生成配置（rust/ → lib/src/rust）
  analysis_options.yaml      排除生成代码与 cargokit
  assets/fonts/              Atkinson Hyperlegible Next / Mono（OFL，附许可文本）
  lib/
    main.dart                入口：选后端（默认 RustBackend）、定数据目录 / 密钥、runApp、测试钩子
    app.dart                 FerryBeamApp：MaterialApp、主题、语言、AppScope；captureApp() 自截图
    launch_options.dart      启动参数（调试 / 截图 / --minimized / --data-dir / --backend / 测试钩子）
    dev/test_hooks.dart      无人值守测试步骤（--join、--send-file、--auto-accept …），见第 4 节
    backend/
      models.dart            数据类型与事件（对应规格 3–6、8 节）
      backend.dart           抽象接口 FerryBeamBackend（对应规格第 8 节 Node 门面）
      fake_backend.dart      FakeBackend：内存假数据 + 可驱动的模拟（演示 / 组件测试）
      rust_backend.dart      RustBackend：经 FRB 调核心库 Node 门面（应用默认）
      rust_mapping.dart      FRB 类型 ↔ models.dart 的纯映射函数（单元测试覆盖）
    state/app_controller.dart  AppController：镜像后端状态、把事件变成 Notice
    platform/
      platform_services.dart       抽象接口 PlatformServices + 测试用 NoopPlatformServices
      real_platform_services.dart  真实实现（两个 MethodChannel + 三个插件）
    theme/tokens.dart, theme.dart  颜色 / 字体 / 形状令牌与 ThemeData
    l10n/app_en.arb, app_zh.arb    文案（gen/ 下是生成物，不要手改）
    ui/
      scope.dart             AppScope（InheritedNotifier）与 context.isWide
      shell.dart             AppShell：三页导航（窄屏底栏 / 宽屏侧栏）、Notice 分发（通知按对话发）、分享入口
      format.dart            字节数 / 时间格式化
      timeline/home_page.dart      首页 HomePage：只有一台其他设备（或没有）时是唯一的对话；两台及以上是对话列表（手机点开占满屏幕，电脑左列表右对话）；拖放
      timeline/conversation_list.dart  对话列表：顶部"消息 · N 台设备在线"，"所有设备"置顶，各设备按最近一条排序，已移除的置灰排末尾，未读数
      timeline/timeline_page.dart  对话页 ConversationPage：ConversationHeader（设备名 + 连接状态）、提示条、消息列表（分组、图片网格、"新消息"浮标）、Composer（按对话决定发给谁；无设备时不可用；已移除设备只读）
      timeline/delivery.dart       发出消息下方的状态（一个词 / "已送达 2/3"）与每台设备的明细
      timeline/send_to.dart        没有明确目标的入口（分享、拖放）的目标选择 TargetDialog 与 sendFromOutside
      timeline/entries.dart        条目：文字卡片（长文字折叠）、文件卡片（各种 FileState 的呈现与操作、发送方进度）、单张图片 SinglePicture、同批图片 PictureGrid
      timeline/full_text_page.dart 长文字的全文页
      timeline/entry_actions.dart  条目"…"菜单的动作（单条 entryActions；图片网格 pictureGroupActions）
      devices/devices_page.dart    设备页：本机（含设备 ID）、成员列表（点开详情）、配对请求卡片与对话框
      devices/device_detail.dart   设备详情页：类型、连接状态、上次在线、设备 ID；本机改名 / 其他设备移除
      devices/add_device.dart      添加设备：一个页面，本机的二维码和配对码 + 扫描 / 粘贴对方的（见第 5 节“添加设备”）
      devices/scan_page.dart       扫码页（mobile_scanner）
      settings/settings_page.dart  设置页（接收文件、存储空间、这台电脑、"高级设置"一行、关于）
      settings/connection_settings.dart  高级设置页 AdvancedSettingsPage：连接服务器、慢速线路、信箱与推送服务器、连接诊断入口、恢复默认
      settings/diagnostics_page.dart "连接诊断"页（高级设置里）：中转设置/地址/是否连上、各设备路径与往返时间、最新日志、复制日志
      widgets/route_glyph.dart     连接状态图形 RouteGlyph / RouteBadge
      widgets/adaptive.dart        iPhone 上用 iOS 样式的对话框 / 开关 / 转圈（FbAlertDialog、showFbDialog、FbSwitch、FbSpinner、useCupertino）；其他平台保持原样
      widgets/action_menu.dart     "…"菜单：电脑上立即弹出的菜单，手机上底部面板
      widgets/qr_view.dart, platform_icon.dart, page_frame.dart（PageFrame、SubPage、SettingRow）
    src/rust/                FRB 生成的 Dart 绑定（不要手改）
  rust/                      桥接 crate ferrybeam_bridge（不属于根工作区；路径依赖 ../../crates/ferrybeam-core）
    src/api/node.rs          暴露给 Dart 的接口：不透明句柄 FbNode（= 共享的 Arc<Node>）+ 普通结构体 / 事件枚举
    src/keys.rs              密钥保护器：Windows DPAPI；Android 用 Kotlin 交来的 KEK 做 ChaCha20-Poly1305 封装；已知文件夹
    src/runtime.rs           桥接层自己的 tokio 运行时（核心库的 async 方法在这里跑）
    src/diag.rs              把 tracing（核心库、iroh）INFO 以上转到 log（logcat / stdout）
    src/android.rs           JNI 入口（installContext / networkChanged → 所有活着的 Node.network_changed()）
  rust_builder/              FRB 生成的 cargokit 构建插件（Gradle / CMake 调 cargo）
  android/app/src/main/
    AndroidManifest.xml
    kotlin/app/ferrybeam/FerryBeamApp.kt     Application：通知渠道、加载 .so、网络变化回调
    kotlin/app/ferrybeam/NativeBridge.kt     JNI 声明
    kotlin/app/ferrybeam/MainActivity.kt     app.ferrybeam/android 通道：分享、通知、服务、组播锁、nodeEnvironment
    kotlin/app/ferrybeam/KeyVault.kt         Android Keystore 包裹的 KEK（files/kek.bin）
    kotlin/app/ferrybeam/TransferService.kt  前台服务骨架 + MulticastLock
    res/                                     图标、字符串（中英）、启动背景
  windows/runner/
    desktop_integration.h/.cpp   托盘、关闭到托盘、单实例、开机自启、通知、app.ferrybeam/desktop 通道
    main.cpp, flutter_window.*   接入上面的类；--minimized、--window=WxH；带 --data-dir 时跳过单实例
  test/app_test.dart         FakeBackend 上的组件测试
  test/rust_mapping_test.dart  RustBackend 数据映射的单元测试（20 个用例，不需要原生库）
  test/rust_backend_e2e_test.dart  两个真实节点同进程端到端（配对 / 文字 / 定向消息的接收名单、投递状态和对话 / 120 MB 文件 / 设置 / 只删本机 / 从所有设备删除）；需 FB_BRIDGE_LIB
  docs/evidence/             Windows / Android 自检的日志节选
  tool/
    link_windows_plugins.ps1 没开"开发者模式"时用目录联接代替符号链接（见 app-toolchain.md）
    make_icons.ps1           生成 Windows .ico 与 Android 旧式启动图标
    shots.ps1                批量启动 Windows 应用并自截图（用 --backend=fake）
    e2e_windows.ps1          本机两个实例互相配对、互发文字、双向传文件（含 120 MB）、强杀续传、核对 SHA-256；-Policy offline 测仅局域网
    e2e_cli_gui.ps1          命令行端常驻进程 ↔ 图形端：配对、双向文字、双向文件、核对 SHA-256
    android_followup.ps1     手机补测（需手机解锁并连 Wi-Fi）：配对、release 速度、空闲路径观察、手机→电脑、双向强杀续传、Offline 全新配对、命令行端 ↔ 手机
    make_test_file.dart      生成与 --send-generated 相同内容的确定性测试文件（核对手机生成的文件）
  docs/screenshots/          截图
```

## 2. 状态管理

没有引入状态管理库。三层：

1. **`FerryBeamBackend`**（`lib/backend/backend.dart`）：唯一的后端接缝。界面层只依赖它。
2. **`AppController extends ChangeNotifier`**（`lib/state/app_controller.dart`）：持有
   `self / circle / settings / pairingRequests`，以及消息的三份状态（点对点模型，`docs/p2p-design.md` 12）：
   `conversations`（对话列表）、`openScope` + `openItems`（当前打开的对话；只有一台或没有其他设备时固定是
   `Scope.everything`，见 `listMode` / `shownScope`）、`items`（本机全部消息的最新一页，给通知、前台服务、测试钩子用）；
   另有 `unread`（各对话的未读数，只在内存里）和 `lastTarget`（目标选择上次用的，存 `<数据目录>/ui-last-target.json`）。
   订阅 `backend.events()`：
   - `TimelineChanged(item)` → 带条目 ID 时只重读这一条（`backend.item`），按 `(stamp, author)` 插入 / 替换 / 移出
     `items` 和当前对话，再重读对话列表；不带 ID 时全部重读。新到的消息按所属对话（`conversationOf`）各发一个 `IncomingNotice`；
   - `TransferProgress` → 原地更新对应文件条目；
   - `PeerStateChanged` → 原地更新成员连接状态；
   - `CircleChanged` → 重读设备圈；
   - `PairingRequested` / `RelayConfirmNeeded` / `BackendError` → 记录并发出 `Notice`。
   另外暴露一条 `notices` 流（新到内容、下载完成、需要确认中转、配对请求、错误），由 `AppShell` 决定
   是弹对话框、SnackBar 还是系统通知。
3. **`AppScope`**（`lib/ui/scope.dart`）：`InheritedNotifier<AppController>`，放在 `MaterialApp.builder`
   里（位于 Navigator 之上，所以对话框和新页面也能拿到）。`AppScope.of(context)` 订阅重建，
   `AppScope.read(context)` 只取不订阅，`AppScope.platformOf(context)` 取平台服务。

平台能力（托盘、分享、剪贴板、通知……）全部经 `PlatformServices` 抽象；组件测试用
`NoopPlatformServices`，所以测试不碰任何 MethodChannel 或插件。

## 3. `FerryBeamBackend` 接口

与规格第 8 节一一对应（文件：`lib/backend/backend.dart`，类型在 `models.dart`）：

| Dart | 规格 `Node` | 说明 |
|---|---|---|
| `start(NodeConfig)` | `Node::start(config)` | 必须幂等：Android 上节点可能已被推送先启动 |
| `device()` / `circle()` | `node.device()` / `node.circle()` | `Circle.members` 含每个成员的 `PeerConnection` |
| `createPairingTicket(kind)` | `create_pairing_ticket(kind)` | 返回 `ferrybeam:pair:<base64url>`；`TicketKind.qr`（60 秒）和 `TicketKind.text`（10 分钟）是两张不同的票据 |
| `voidPairingTickets()` | `void_pairing_tickets()` | 离开“添加设备”页时调用：没用过的票据全部作废 |
| `pair(ticket)` | `pair(ticket)` | 取代 `join`。谁加入谁由核心库决定；成功后两台设备各收到一条 `Paired` 事件 |
| `respondPairing(id, accept:)` | `respond_pairing` | 只有“别的设备用了本机的文字配对码、而本机已有其他设备”时才有请求要回答 |
| `removeMember(id)` / `rename(name)` | 同名 | |
| `sendText(text, to)` / `sendFiles(paths, to)` | 同名 | `to` 是 `SendTo.all` 或 `SendTo.devices([...])`；返回条目 ID。文件只引用路径（电脑） |
| `sendFilesMoving(paths, to)` | `send_files_moving` | 手机：把应用自己的缓存副本移进 `<数据目录>/files/sent/` 再发送 |
| `markExported` / `deleteStored` / `cleanup(dryRun)` / `storageUsage` | 同名（core-api 第 16 节） | 收到的文件存应用内部，见第 11 节；`filesRoot` = `<数据目录>/files` |
| `timeline(scope, {before, limit})` | `timeline(scope, before, limit)` | 新的在前；`scope`：`Scope.everything` / `allDevices` / `withDevice(id)`；`before` 是 `ItemId(author, stamp)` |
| `item(id)` / `conversations()` | 同名 | 一条消息（没有则 null）；对话列表 |
| `download` / `cancel` / `confirmRelay(item, allow:)` | 同名 | |
| `delete(item)` / `deleteEverywhere(item)` | `delete` / `delete_everywhere` | 只删本机 / 从所有当事设备删除 |
| `settings()` / `setSettings()` | 同名 | `NodeSettings`：中转策略、自动下载上限、中转设置（`relayMode`：官方（= 没有选过）/ iroh 公共 / 自定义 + `relayUrl`）、服务端地址（`null` = 官方服务端） |
| `relayConnected()` | `relay_connected()` | 此刻是否连着所选的中转；`AppController` 每 5 秒查一次 |
| `setPushToken(provider:, token:, topic:)` / `handlePush(payload)` | `set_push_token` / `handle_push` | `provider` 为 `fcm` / `apns` / `apns-sandbox`，`topic` 是 APNs 的 Bundle ID；`payload` 是 FCM data（`t` / `from` / `p`） |
| `envelopeOpenKey()` | `envelope_open_key` | 只给 iOS 通知服务扩展（`lib/platform/ios_push.dart` 直接交给钥匙串） |
| `events()` | `events()` | 广播流，不重放 |
| `shutdown()` | 同名 | |

消息模型（`models.dart`，`docs/p2p-design.md` 11.1）：`TimelineItem` 带 `isMine`、`authorName`、`toAll`、`recipients`（`Recipient`：设备、名字、是否本机）、
`deliveries`（仅本机发出的；`Delivery`：设备、`DeliveryState`〔waiting / sent / delivered / expired / cancelled / refused〕、更新时间）；
`FileItem.recipients` 已删除。`Recipient` 和 `Conversation` 带平台（已移除的设备取最后见到的，从没见过为 null）。`Conversation`：范围、名字、平台、是否在册、最近一条。

**桥接层（2026-11-18，接核心 9e8db8b，`docs/p2p-design.md` 16 步骤 4）**：`rust/src/api/node.rs` 新增 `FbSendTo`（`All` / `Devices{devices}`）、
`FbScope`（`Everything` / `All` / `With{device}`）、`FbRecipient`、`FbDelivery`、`FbConversation`；`FbItem` 加 `hlc`、`to_all`、`recipients`、
`deliveries`，`FbFile.recipients` 删除；`FbEvent::Error` 加 `device`。方法：`send_text(text, to)`、`send_files(paths, to)`、
`send_files_moving(paths, to)`、`timeline(scope, before, limit)`、`conversations()`、`item(id)`、`delete`（只删本机）、`delete_everywhere`。
`wait_delivered` 没有暴露（只给命令行端的一次性命令用）。投递状态在 Dart 侧映射（`rust_mapping.dart` 的 `deliveryStateFromCore`，
不认识的状态当作 `cancelled`，即不显示）。`member_forked` 的提示改用事件里的完整设备 ID（没有时仍从 message 里取前 10 位）。
**来源都不在了**的文件（`source_unavailable` + `error_code = not_member`）显示"「X」已不在你的设备里，这个文件无法再下载。"，不再显示"等待「X」上线"。

验证（2026-11-18，Windows 开发机）：桥接层 `cargo check` / `cargo clippy --all-targets`（无警告）/ `cargo test --lib`（3 个通过）/ `cargo fmt --check`；
`flutter_rust_bridge_codegen generate`（2.13.0）重新生成绑定；`flutter analyze`、`flutter test`（加 `--no-pub`）全部通过；
进程内端到端 `test/rust_backend_e2e_test.dart`（release DLL）10 个用例全部通过（120 MB 220 MiB/s）；`flutter build windows`（release）
和 `flutter build apk --release --target-platform android-arm64` 编译通过，两者的 Dart 产物里没有测试钩子的字符串。
**没有在真机或窗口里实际操作过**；端到端脚本（`tool/e2e_*`）没有跑。
注意：`build/windows/x64` 里若残留旧仓库路径（`D:/pro/anysend`）生成的 CMake 缓存，`flutter build windows` 报"Unable to generate build files"，删掉该目录即可。

事件（`sealed class BackendEvent`）：`TimelineChanged`（带可空的条目 ID）、`TransferProgress`、`PeerStateChanged`、
`PairingRequested`、`RelayConfirmNeeded`、`BackendError`，**外加规格里没有的 `CircleChanged`**（见下）。

文件条目的本地状态 `FileState`：`remote / queued / transferring / awaitingRelayConfirm /
awaitingDirect / done / local / sourceUnavailable / failed`。界面对每一种都有对应呈现
（`ui/timeline/entries.dart` 的 `_FileStatus`）。

另外几处为接真实核心库而加的接口变化（`FakeBackend` 同步实现）：
`pendingPairingRequests()`（界面晚于事件出现时补读配对请求，`AppController.init` 会调用）；
`TransferProgress.state`（核心库的进度事件带状态，例如最后一条是 `done`）。`NodeConfig.downloadDir` 已随内部存储删除；
事件新增 `StorageWarning`（核心库 `storage_warning`，启动时不发，应用启动时自己读 `storageUsage`）。

### RustBackend（`lib/backend/rust_backend.dart`）

- 桥接层 `rust/src/api/node.rs` 暴露不透明句柄 `FbNode`（内部是 `Node::start_shared` 返回的进程级共享 `Arc<Node>`），
  方法与 `docs/core-api.md` 第 5 节一一对应；数据是普通结构体，枚举类字段用核心库稳定的 snake_case 字符串
  （`"direct"`、`"need_relay_confirm"`、`"invalid_ticket"` …），Dart 侧在 `rust_mapping.dart` 里用 `switch` 映射，
  所以映射逻辑可以脱离原生库做单元测试（`test/rust_mapping_test.dart`）。
- 加载桥接库：Windows 上 `main.dart` 显式加载程序目录下的 `ferrybeam_bridge.dll`（`_bridgeLibrary()`）。flutter_rust_bridge
  默认的加载器会先找"当前目录\rust\target\release\"（以及环境变量 `FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR` 指的目录），
  打包后的程序也一样——从 `app\` 目录启动时会加载那里的开发构建，
  也意味着当前目录里被放进的同名 DLL 会在 FerryBeam 里运行。已验证：当前目录放一个假 DLL，程序照常启动。
  `flutter test` 里的进程内端到端测试仍走默认加载器（或 `FB_BRIDGE_LIB`），所以先 `cargo build --release` 再跑。
- 核心库的 async 方法（`join`、`send_files`、`set_settings`、`shutdown` …）在桥接层自己的 tokio 运行时上执行（`on_rt`）。
- **事件"先订阅再重读"**：`RustBackend.start` 打开唯一一条 FRB 事件流，Rust 侧订阅 `node.events()` 后先发一条
  `FbEvent::Subscribed`，`start` 等到它才返回；之后 `AppController.init` 才去读 `device / circle / settings /
  pendingPairingRequests / timeline`。`Lagged` 和 `removed_from_circle` 映射为"全量重读"（`CircleChanged + TimelineChanged`）；`removed_from_circle` 同时作为错误事件交给 `AppController` 显示提示（见 3 节"成员模型变化"）。
- 错误：桥接层返回 `FbError{code, message}`，`RustBackend` 统一转成 `BackendException(code, message)`；`code` 即核心库错误码。
- 吞吐（`bytesPerSecond`）由 `RustBackend` 按进度事件 2 秒滑动窗口计算；已完成下载的路径取核心库持久化的 `done_path`。
- 发送方进度：`UploadProgress` 事件与可重读的 `uploads()`（`AppController.uploads`）。Android 上只有上传在进行时，前台服务也会保持
  （通知标题"正在发送 N 个文件"）。时间线的文件卡片显示每台设备的下载进度和送达状态（见第 5 节"发送方的进度"）。
- 发送前的准备：核心库的 `send_files` 先把每个文件完整读一遍算内容哈希，条目算完才出现。`SendPreparing` 事件
  （`send_id`、第几个 / 共几个文件、已读 / 总字节）进 `AppController.preparing`，时间线发送框上方显示"正在准备发送"进度条
  （多文件时显示"第 N 个，共 M 个"），界面其余部分照常可用；Android 上准备阶段也启动前台服务（通知标题"正在准备发送"）。
  调用失败时核心库不发结束事件，所以 `AppController.sendFiles` 在没有进行中的调用时清空残留项。
- 数据目录打不开（`storage`：数据库布局与当前构建不一致或已损坏；或 `key_protector`）：启动页显示说明和
  "清除本机数据并重新开始"按钮，确认后 `shutdown()` → 删除数据目录（含收到的文件）→ 重新 `start`，本机成为新设备、需要重新配对。
  新设备的设置都是空的，即官方中转和官方服务端，不需要另外处理。
- 准备耗时（Windows，本机 SSD，文件刚写完、在系统缓存里）：1 GB 361–569 ms，120 MB 约 50 ms；冷缓存和手机上的耗时未测。
- 回答配对请求用 `respond_pairing_wait`：对方确认采用本圈后才返回；中途断开得到 `pairing_interrupted`。
- 日志：见下面"连接诊断与持久日志"。`--log=iroh=debug,ferrybeam_core=debug` 追加过滤指令（路径选择日志在 `iroh::_events::path::*`），
  追加的行同样写进持久日志。
- 错误文案：`localizedError()`（`ui/format.dart`）为 `invalid_ticket`、`pairing_interrupted`、`mailbox_full`、`mailbox_forbidden` 提供中英文；
  其余错误码仍显示核心库的英文 `message`。
- 界面上没有"重置 / 退出并清空"入口（本阶段不做）；核心库的 `shutdown()` 现在会释放全部文件句柄，以后加这个入口时可以关闭节点后直接删除数据目录。
- 核心库的 `waiting_peer` 在界面上显示为 `queued`（界面没有单独的"等成员上线"状态）。
- `start` 幂等；同一数据目录第二次 `start_shared` 拿到同一个节点。

### 连接诊断与持久日志（2026-11-17）

**持久日志**：所有构建（包括正式版）都写 `<数据目录>/logs/ferrybeam.log`，超过 2 MB 时改名为 `ferrybeam.log.1`（覆盖上一份）
再开新文件，两份合计不超过约 4 MB。实现：桥接层 `rust/src/diag.rs` 的 tracing 层（过滤默认 `info` 加 `QUIET_LOG_DIRECTIVES`），
打码、写文件、轮换、读尾部在核心库 `ferrybeam_core::logfile`（单元测试在那里）。同一条警告一小时内只写一次
（iroh 的"IPv4 address detected by QAD varies by destination"每 25 秒一次，否则空闲时每小时约 40 KB）。
命令行端仍只写 stderr。

**格式**：`时间(UTC) 级别 target: 消息 键=值…`，例如

```
2026-11-17 07:18:38.122Z INFO  ferrybeam_core::net: network started relay=official urls=https://… policy=default sockets=[0.0.0.0:64535, [::]:56062]
2026-11-17 07:18:41.159Z INFO  ferrybeam_core::net: home relay connected url=https://aps1-1.relay.n0.iroh.link./
2026-11-17 07:18:41.264Z INFO  ferrybeam_core::net: peer path peer=8e9ebb48 path=direct addr=lan rtt=0.5ms
2026-11-17 07:18:47.495Z INFO  ferrybeam_core::xfer: transfer ended dir=receive item=eeb3b512:4 peer=eeb3b512 size=62.9 MB result=done took=1.125s received=62.9 MB speed=66.2 MB/s paths=direct resumed_from=0 interruptions=0
```

**核心库的 info 事件**：`network started`（中转设置 `official` / `iroh_public` / `custom` / `off`、中转地址、策略、绑定端口）；
`home relay connected` / `home relay lost` / `home relay unreachable`（附错误；iroh 1.4 的公开接口拿不到到中转的延迟）；
`network changed`；`peer path`（路径 direct/relay、对方地址类别 lan/public/relay、往返时间）/ `peer offline`；
`registered with the server` / `server registration failed`；`transfer ended`（收发两个方向各一行：结果 done / failed 的错误码 /
cancelled / stopped〔关机或暂停，之后续传〕/ interrupted〔发送方这一段中断〕、大小、耗时、平均速度〔只算实际传数据的时间〕、走过的路径、
续传起点、中断次数）；`pairing: ticket created / request received / joining / joined the circle / device joined the circle / join failed / pairing failed`。
2026-11-20 起补了生命周期、推送、信箱、消息收发等，见下面"日志里能看到什么"。

**打码**（写到任何地方之前，`logfile::mask`，规则与原来诊断页的 `maskPublicAddr` 相同）：公网 IPv4 → `a.b.x.x`；全局 IPv6 → 前两组 + `:x:x…`；
私网、回环、链路本地、100.64/10、IPv6 ULA 保留；16 位以上的十六进制串（设备 ID、密钥、哈希）和 10 位以上含字母的截成前 8 位。
核心库的 `DeviceId::short()` 也改为 8 位。日志里不写文件名、文字内容、配对码和密钥；设备名会写。

**量**（2026-11-17 本机两个节点同写一个文件、iroh 公共中转实测）：去重前空闲 120 秒 2.6 KB（几乎全是上面那条警告）；
去重后空闲 180 秒 0.75 KB（一次 home relay 切换的 5 行）。估计空闲每小时几 KB 以内（公共中转会按延迟换 home relay；
官方中转只有一个，只在断线重连时有行）。每次文件传输 2–3 行（约 0.6 KB），配对约 8 行。2 MB 够记很久的正常使用；
开 `--log=iroh=debug` 时很快（实测约 2 KB/秒），只用于排查。

**连接诊断页**（设置 → 高级设置 → 连接诊断，`ui/settings/diagnostics_page.dart`）：每 3 秒刷新。上面是当前状态
（中转设置、中转地址〔本机宣告的 home relay，没有时用自定义地址〕、是否连上）和每台设备的路径与往返时间（`Member.rtt`，
来自核心库 `Member::rtt_ms`）；下面是最近 300 行日志，最新的在上面。"复制日志"复制两份文件的最后 1 MB。
它取代了原来只能用启动参数打开的"连接详情"页（`ProbePage`）。启动参数 `--open=diagnostics` 直接打开它。

### 日志里能看到什么（2026-11-20）

排查用户设备上的问题时，从 `<数据目录>/logs/ferrybeam.log` 能读出下面这些事件（都是 info 级别，除非写明 warn）。
`target` 以 `ferrybeam_core::` 开头的是核心库，`app::dart` / `app::ios` / `app::macos` / `app::android` 是应用自己写的
（Dart 经桥接层 `write_log`，Swift 经 C 入口 `ferrybeam_log`，Kotlin 经 JNI `NativeBridge.writeLog`，都在 `rust/src/diag.rs` 的
`app_line` 汇合：同样打码、同样的"相同警告一小时一次"，不受过滤级别影响）。节点打开日志文件之前写的行（启动、被推送拉起）
先留在内存里（最多 200 行），打开后带原来的时间写进去。

条目 ID 写成 `作者前 8 位:stamp 末 6 位`（`ItemId::short()`，例如 `8e9ebb48:123456`）：完整的 stamp 有 18 位，
会被打码截成前 8 位，几分钟内的消息都一样，分不开。设备 ID 是前 8 位。日志里没有消息文字、文件名、配对码、密钥和推送令牌。

| 类别 | 日志（样例，省略时间和级别） | 什么时候 |
|---|---|---|
| 启动 | `app::dart: app starting (ios Version 26.1 (Build …))` | Dart 一启动 |
| | `app::ios: launched (by the user \| by a push \| by Bluetooth \| …)` | iOS 启动时 iOS 给的原因 |
| | `ferrybeam_core::node: node started device=8e9ebb48 version=0.1.0` | 节点起来 |
| | `app::dart: node did not start: storage`（warn） | 节点启动失败（错误码） |
| | `app::dart: clearing the data directory; starting as a new device` | 用户在启动失败页选了清除本机数据 |
| 前后台 | `app::dart: app in background` / `app in foreground (512 s in background)` | 手机：`paused` ↔ `resumed`；桌面：窗口 `hidden` ↔ `resumed`。只有 `inactive`（下拉控制中心、失去焦点）不记 |
| | `app::dart: app detached (the engine is stopping)` | 引擎停止 |
| 唤醒 / 推送 | `app::ios: wake push received (from 8e9ebb48, app in background)` | iOS 收到 `wake` 静默推送（`mail` 推送由通知扩展显示，主应用看不到） |
| | `ferrybeam_core::server_link: push received kind=wake from=8e9ebb48 embedded=false` | 有推送交给核心库（`handle_push`，目前只有测试和以后的 Android 推送走这里） |
| | `app::ios: APNs token received (sandbox: false)` / `no APNs token: …`（warn）/ `no APNs token within a minute`（warn） | iOS 推送令牌（不记令牌本身） |
| | `ferrybeam_core::node: push token saved push=apns` | 令牌交给核心库（只记服务种类） |
| | `app::dart: push token not registered: unsupported` | 没有服务端时 |
| | `app::dart: notification permission: allowed \| refused` | 第一次问通知权限的结果 |
| 网络 | `app::ios: network changed (satisfied en0,pdp_ip0)` / `app::android: network changed (available), telling the core` | 系统报告网络变化（iOS / macOS 的接口列表；Android 的回调种类） |
| | `ferrybeam_core::node: network changed` | 核心库重新检查连接（iOS 回到前台、收到唤醒推送时也会有这一行） |
| 服务端 | `registered with the server members=2 push=apns` | 登记成功（`push=none` 表示没有推送令牌） |
| | `server registration failed (retry in 4s): …` | 前 3 次失败（之后 debug） |
| | `mailbox read envelopes=2 skipped=0` | 读到信箱里的信封（空的定时读取不记） |
| | `mailbox read failed: …` / `mailbox read works again` | 连续失败只记第一次，恢复时记一行 |
| | `offline delivery: envelope stored on the server peer=8e9ebb48 messages=1 ops=0` | 对方不在线，消息存进服务端信箱 |
| | `delivery refused by the server (retrying later): …` / `offline delivery failed (retry in …)` | 第一次被拒 / 第一次失败（之后 debug） |
| | `wake requested peer=8e9ebb48 queued=true` | 请服务端推送唤醒对方；`queued=false`：对方没有推送令牌或服务端没配这种推送 |
| | `wake request failed: …` / `wake request rate limited for 30s` | |
| | `server rate limited this device for 30s` | 服务端限速 |
| 消息 | `message sent texts=1 files=0 retractions=0 to=all recipients=2 items=8e9ebb48:123456` | 本机发出一次（一次发多个文件是一行，ID 最多列 4 个） |
| | `messages received from=3fa9c0d1 texts=1 files=0 deleted=0 refused=0 items=3fa9c0d1:654321` | 收到（`from=mailbox`：来自信箱）；全是重复的不记 |
| | `message deleted on this device item=…` / `message deleted everywhere item=… retraction=true` | 用户删除 |
| 文件 | `download queued item=… size=62.9 MB have=0 B` | 开始（或续传）下载，自动和手动都是这一行 |
| | `transfer ended dir=receive\|send item=… result=done\|cancelled\|stopped\|interrupted\|<错误码> paths=direct,relay …` | 一次传输结束（已有，见上面"格式"） |
| | `automatic download not started item=…: …` / `download not resumed item=…: …` | 超过大小限制、空间不够、没有来源 |
| | `download cancelled by the user item=…` | 用户取消 |
| | `app::android: transfer service started` / `stopped` / `could not enter the foreground: …`（warn）/ `foreground time limit reached`（warn） | Android 前台服务 |
| 蓝牙 | `bluetooth adapter on=false` | 系统报告蓝牙开关 / 可用性变化（iOS 切后台时报告不可用也是这一行） |
| | `bluetooth started scan=true` / `bluetooth stopped` | 核心库开始 / 停止广播和扫描（已有） |
| | `app::dart: bluetooth permission: granted` / `bluetooth handed to the core` / `bluetooth taken from the core` | 权限结果（变化时才记）、接上 / 断开原生层 |
| | `app::dart: bluetooth send refused: …`（warn） | 原生层拒绝一条命令 |
| 其他 warn | `app::dart: notification not shown: …` / `notification keys not saved: …` / `saved copy not recorded: …` | 原来被静默吞掉的平台错误 |
| | `app::android: Keystore unavailable (…)` / `refused 1 shared item(s)` | |

刻意不记：每分钟一次的空信箱读取、BLE 每条链路的收发、扫描开关的切换（debug）、Dart 侧读写界面偏好文件的失败、
图片预览失败；消息文字、文件名、完整设备 ID、推送令牌、配对码一律不记。

### 数据目录、密钥

收到的文件存在应用内部（`<数据目录>/files/`，见第 11 节）。

| | 数据目录 | 设备私钥保护 |
|---|---|---|
| Windows | `%LOCALAPPDATA%\FerryBeam`（已知文件夹 API） | DPAPI（当前用户，附加熵 `ferrybeam identity key v1`），`rust/src/keys.rs` |
| Android | `files/ferrybeam`（应用私有） | Keystore：`KeyVault.kt` 在 Keystore 里生成 AES-256-GCM 包裹密钥，用它加密一个随机 32 字节 KEK 存在 `files/kek.bin`；启动时 Kotlin 解出 KEK 经通道交给 Rust，Rust 用 ChaCha20-Poly1305 封装身份密钥（`identity.key` = `FBK1` + `FBS1` + nonce + 密文）。Keystore 不可用时退回核心库的 `PlainKeyProtector`（日志里有告警） |
| `--data-dir=PATH` | `PATH` | 同平台 |

Android 清单加了 `android:allowBackup="false"`：设备身份不应随备份恢复到别的设备（`kek.bin` 离开 Keystore 也解不开）。

### 蓝牙（2026-11-18，分支 `ble`，契约见 `docs/ble-design.md` 第 5、6 节）

- 桥接：`FbConfig.enableBle`（`main.dart` 对四个图形端都传 `true`）；`FbNode.bleAttach()` 返回核心库命令的流
  （`FbBleCommand`），`bleDetach` / `bleAdapter` / `bleLinkUp` / `bleLinkDown` / `bleChunk` / `bleSent` 是同步调用。
  驱动的实现在 `rust/src/ble.rs`（放在 `api` 外，免得 codegen 解析）。
- `lib/platform/ble_bridge.dart`：`BleBridge` 把命令一对一转成 `app.ferrybeam/ble` 的调用（不等待返回，通道保证顺序），
  把原生上报的 `adapter / linkUp / linkDown / chunk / sent` 转给节点。通道不存在（`MissingPluginException`）时
  静默不启用。只在 `RustBackend` 下创建；`FakeBackend` 和组件测试里 `AppController.ble` 为 null。
- 时机（`AppController` 的 "bluetooth" 一段）：`main` 在通知权限问完之后调用 `enableBluetooth()`，两个系统弹框不会同时出现。
  `permission` 已是 `granted` 就立即接上，由核心库决定何时 `start`；是 `needed` 时，第一次"打开添加设备页"
  （`showAddDevice` → `addDeviceOpened()`）或"圈里已有其他设备"（启动时和每次圈子变化时检查）才调用一次
  `requestPermission`，问过的标记在 `<数据目录>/ui-ble.json`；之后不再自动弹，用户在系统设置里开了，下次检查时自动接上。
  "清除数据并重新开始"前先摘掉。
- 测试：`test/ble_bridge_test.dart`（假通道 + 假节点：两个方向的映射、没有通道时静默）。

### 发现的核心库问题与接口缺口（已转核心负责人；应用层没有改核心库）

第二阶段报告的 6 项，核心库已处理，本次回归结果：

| # | 问题 | 现状 |
|---|---|---|
| 1 | 共享实例 `shutdown()` 后数据库文件仍被占用 | **已修复并验证**：端到端测试关闭两个节点后直接 `tmp.delete(recursive: true)` 成功 |
| 2 | 对端被强杀后约 30 秒才重连 | **已修复并验证**：`e2e_windows.ps1` 第二阶段 B 重启后 4 秒内续传完成 1 GB（之前 31 秒才重连） |
| 3 | 同一局域网的成员路径在直连 / 中转之间跳变 | 核心库只加了防护（中转需连续 15 秒才询问、降级需持续 3 秒才上报）。Windows 双实例空闲 8 分钟**未再观察到跳变**（见 4.x 节"路径观察"）；但"强杀并重启接收方"那一轮里，发送方 A 在续传完成时报告 `upload … via=relay`，随后 `peer … is relay`，接收方同时报告 `via=direct`——两端对同一条连接的路径判断不一致，仍值得核心负责人看。手机与 Windows 之间（2026-11-16，手机保持唤醒）空闲 5.5 分钟也未复现，见第 8 节 Android 补测 |
| 4 | 完成的文件不带"最后走的路径" | 已提供 `done_path`，桥接层的临时记忆已删除 |
| 5 | 无网络时 mDNS 告警刷屏 | 应用已在日志过滤里加 `QUIET_LOG_DIRECTIVES`；手机无网络时的效果未实测（手机锁屏期间没有断网条件） |
| 8 | 安全重做后强杀续传变慢（观察） | `e2e_windows.ps1` 第二阶段两次都通过，但 B 重启后续传要 16–17 秒（重做前 4 秒）：发送方 A 在 B 被强杀后把旧连接报告为 `relay`（`upload aborted … via=relay`、`peer … is relay`），约 9 秒后才回到 `direct`，期间按发送方执行的中转策略不发字节。同一台电脑上不可能真的走中转，和第 3 项的线索一致，转核心负责人 |
| 7 | 核心库安全重做（60a7c33）之后 | 桥接层补 `SendPreparing`；`leave_circle` / 被移除后时间线保留；中转策略改由发送方执行（条目的"等待直连 / 需要确认"可能来自发送方的判定）；移除设备在极少数情况下会让本机也需要重新配对（确认框文案已说明） |
| 6 | 发送方没有上传进度 | 已提供 `UploadProgress` / `uploads()`，应用已接上（前台服务）；2026-11-17 起文件卡片显示进度和送达状态（模拟器 → Mac 实测"已收到"出现；这个词 2026-11-19 起并入"已送达"）。Android 前台服务的效果未实测 |

### 连接设置与用词：面向不懂技术的用户（2026-11-16）

原则：用户只需要知道"连上没有、传到哪了还要多久、慢或传不了时能做什么"。任何地方都有默认值，默认就是最优；首次启动不让用户选任何东西。

**设置页**（2026-11-17 起）：没有任何连接选项，只有一行带箭头的"高级设置"，点开是单独的一页（iOS"设置"那样的二级页）；
改过里面的连接选项时这一行右侧显示"自定义"。高级设置页里是：

- 连接服务器：FerryBeam 官方中转（默认）/ iroh 公共中转 / 自定义中转（地址校验 + 用户点了才做的"测试连接"，探测 `GET /generate_204`，先 HTTPS 后 HTTP 80）/ 不连接，仅局域网。固定四项，**没有"自动"**：选了哪个就用哪个，不探测可用性、连不上也不换用别的（选 iroh 公共中转时，由 iroh 在它的几个中转里挑最近的）。"官方"就是核心库里"没有选过"（数据库里没有 `relay` 这一项），官方地址是核心库常量，任何构建都一样；首次启动、安装、"清除本机数据"都不写入默认值。
- 文件经慢速线路（中转或蓝牙）传输（2026-11-19 改为两项）：超过 N 的文件先询问（默认，N 用滑块选：1 / 5 / 10 / 25 / 50 / 100 MB / 不限，默认 10 MB）/ 不允许，只在直连时传。对中转和蓝牙都生效，直连不受限；选"不连接，仅局域网"时照样可改（作用于蓝牙）。见下"文件经慢速线路"。
- 信箱与推送服务器地址（留空 = 官方服务端）。
- 连接诊断（入口行）。

连接选项不是默认时，慢速线路一节下面出现"恢复默认"。切换连接服务器会重启网络端点、连接断开几秒，有传输在进行时先确认；改慢速线路的规则不重启网络，立即生效。
文件卡片上的"更改设置"和"连不上服务器"提示的"查看设置"都直接打开高级设置页（`AppShell.openAdvancedSettings`）。
界面组件：`ui/settings/connection_settings.dart`（`AdvancedSettingsPage`、`ServerChoice`、`SlowLineChoice`、`ChoiceRow`；`ServerChoice` 不依赖设置页，可放进以后的首次启动页）。
选择列表在 iPhone 上是右侧对勾（iOS 设置的样式），其他平台是左侧圆点。

**与核心库的对应**（`backend/connection_choice.dart`）：

| 连接服务器 | 文件经慢速线路 | 核心 `relay_policy` | 核心 `relay` | 核心 `server_url` | 应用自己记的（`<数据目录>/ui-prefs.json`） |
|---|---|---|---|---|---|
| 官方（默认） | 超过 10 MB 先询问 | `default` | `official`（不存） | 不变 | — |
| iroh 公共 | … | … | `iroh_public` | 不变 | — |
| 自定义 | … | … | `custom`：用户地址 | 不变 | — |
| 任一（含仅局域网） | 超过 N 先询问 / 不限 / 不允许 | 不变 | （同上） | （同上） | 核心 `slow_files` = 字节数 / `unlimited` / `never`（2026-11-19 起；上面各行"文件经慢速线路"一列的旧写法作废）。应用只在 `ui-prefs.json` 里记 `slowLimit`：选了"不允许"时滑块原来的位置 |
| 不连接，仅局域网 | 照常生效（作用于蓝牙），可改 | `offline` | 保持原值 | 不变 | — |

反推覆盖核心能存的所有组合（含命令行端写下的）：`offline` 一律是"仅局域网"；否则按核心的 `relay`：`official` 是"官方"，`iroh_public` 是"iroh 公共"，`custom` 是"自定义"（即使地址恰好是官方地址）。
新设备（包括"清除本机数据并重新开始"后）的中转设置就是"没有选过"，即官方中转，不按是否新装另作处理。

**连不上服务器的提示**：`AppController` 每 5 秒调一次 `relayConnected()`；策略不是"仅局域网"且连续 30 秒没连上时 `relayDown` 为真，
时间线顶部显示"连不上服务器，现在只能和同一个 Wi-Fi 下的设备互传。"和"查看设置"（打开高级设置页）；连上后自动消失。
不出现"中转""直连""离线"这类词。改连接设置后重新计时。组件测试见 `test/app_test.dart` 的 "server out of reach"。

**测试不碰官方服务**：带测试钩子的构建（`FB_TEST_HOOKS=true`）启动核心时 `official_services = false`
（`main.dart` 传 `RustBackend(officialServices: !kTestHooks)`），中转留在默认时用 iroh 公共中转、不用服务端；设置页仍显示"官方"被选中。
`test/rust_backend_e2e_test.dart` 同样传 `false`；组件测试用 FakeBackend，不联网。命令行端由环境变量
`FERRYBEAM_NO_OFFICIAL_SERVICES=1` 做同样的事，`e2e_mac_android.py`（也被 `e2e_ios.py` 引用）、`e2e_cli_gui.ps1`、`android_followup.ps1` 都设了它。组件测试 `test/connection_choice_test.dart` 对每种组合做往返。

旧设计 → 新设计：

| 旧（第二阶段） | 新 |
|---|---|
| 中转策略"大文件先问我"（`default`） | 高级 → 文件经慢速线路"超过 N 的文件先询问"（默认 10 MB；2026-11-19 起，此前是"自动 / 每次先问我"） |
| 中转策略"文件只在直连时传"（`direct_only`） | 高级 → 文件经慢速线路"不允许，只在直连时传" |
| 中转策略"完全不使用服务器"（`offline`） | 高级 → 连接服务器"不连接，仅局域网" |
| 服务器 → 中转服务器（裸输入框） | 高级 → 连接服务器：官方 / iroh 公共 / 自定义（带校验和测试）/ 仅局域网 |
| 服务器 → 信箱与推送服务器 | 高级里同名一项 |

**文件经慢速线路**（2026-11-19 改定，取代原来的"自动 / 每次先问我 / 不允许"和应用代答）：

- 规则全部在核心库（设置 `slow_files`，`docs/core-api.md` 11.4），应用不再代答，也没有自己的门槛；`ConnectionPrefs` 只记滑块位置。
  `backend/connection_choice.dart`：`slowLimitStops`（滑块的 7 个档位）、`connectionOf` / `applyConnection`；Dart 侧的类型是 `SlowFiles`（`backend/models.dart`）。
- 设置页（`SlowLineChoice`）：第一项标题随滑块变——"超过 10 MB 的文件先询问"，拖到最右是"所有文件直接传输，不询问"；选中时下面是滑块（松手才保存）。
  第二项"不允许，仅在直连时传输"。在用共享中转时，卡片下方一行说明硬上限（"……不能超过 100 MB，此限制不随以上设置改变"）。
- **不弹窗、不发通知**：文件超过门槛时核心库把它挡住（状态 `awaitingRelayConfirm`），条目上显示"文件较大，当前线路较慢，预计需要 X。连接到更快的线路后将自动传输。"
  和按钮"立即传输（较慢）"（另有"取消""更改设置"）。预计时间用这条线路最近一次实测速度，没有就说"较长时间"。按钮调用 `confirm_relay(true)`：每个文件只问一次，同意对所有慢速线路有效（2026-11-19 起）。
  原来的 `RelayConfirmNotice`（提示条 / 后台通知）和"等待更快线路"按钮已删除——不点按钮就是等。
- **共享中转的硬上限**与滑块无关：`backend/relay_limits.dart` 的 `relayFileLimit`（构建参数 `FB_RELAY_MAX_FILE_MB`，默认 100）在启动节点时传给核心库
  （`FbConfig.shared_relay_file_cap` → `Tuning::shared_relay_file_cap`），由核心库执行：官方中转和 iroh 公共中转上超过它的文件不传，
  条目显示"此文件过大，无法通过当前线路传输……"，没有按钮；滑块设成"不限"也一样。蓝牙和自建中转没有上限。
- "不允许"时条目显示"正在等待更快的线路。根据你的设置……"，有"更改设置"，没有"立即传输"。
- 传输中的条目照旧：走慢速线路时显示"当前线路较慢，预计还需 X……"。
- 蓝牙与中转用同一套规则和同一个门槛（核心库把蓝牙连接报成单独的 `bluetooth`，`PeerConnection.isSlow` 对两者为真）。
  已知不足：等待是因为**对方**设了"不允许"时，条目是普通的"正在等待更快的线路"，蓝牙上此时显示的"立即传输（较慢）"按了没有效果（接收方分不清是哪一侧在等）。

**用词对照**（主界面、通知、错误提示；高级设置和"连接诊断"页保留技术词）：

| 旧 | 新（中文） | 新（English） |
|---|---|---|
| 直连 / 中转 / 离线 | 已连接 / 已连接，速度较慢 / 未连接 | Connected / Connected, slower / Not connected |
| 票据 | 配对码 | pairing code |
| 走中转 / 等直连 | 立即传输（较慢）；"等更快的线路"按钮 2026-11-19 已删除，不点就是等 | Send now (slower) |
| 「X」现在只能经中转连接… | 「X」现在只能通过较慢的线路连接… | X can only be reached over a slow line… |
| 已暂停，等与「X」直连后继续 | 正在等待更快的线路，连上后自动继续 | Waiting for a faster line… |
| 设备圈 | （不再出现）"和另一台设备连在一起" | linked with the other one |
| 连接自检 | 连接诊断 | Connection diagnostics |
| 错误码 / 英文原始错误 | 每个错误码一句"发生了什么、怎么办"；原始信息在"详细信息"里 | same |

错误码全部有文案（`ui/format.dart` 的 `localizedError`），未知码显示"出了点问题，没有完成。请稍后再试。"；提示条带"详细信息"按钮，弹出原始 `code` 与英文信息。启动失败页的原始错误也收进"详细信息"。

### 成员模型做减法（2026-11-19）

核心库按机主的新原则简化了成员模型（`docs/core-api.md` 第 13 节），应用跟着删掉了对应的状态和文案：

| 核心库变化 | 应用 |
|---|---|
| 删除 `Circle.leaving`（退出、被移除都立即换成单人圈） | `Circle.leaving`、`AppController.leaving`、时间线的"正在断开"提示、发送框的拒绝发送都删除；文案 `leavingBanner`、`composerLeaving` 删除 |
| 删除错误码 `not_recognized`、`member_forked`、`log_rewound` | `NotRecognizedAlert`、`ForkedAlert` 删除，`CircleAlert` 只剩 `RemovedAlert`；文案 `notRecognizedBanner`、`forkedBanner`、`forkedRemove`、`errNotRecognized`、`errMemberForked`、`errLogRewound` 删除 |
| 被移除或退出的设备经一次新的配对直接回来 | `removedBanner` / `errRemoved`："此设备已不再与你的其他设备配对，已有的内容仍然保留。重新添加即可继续使用。"；提示条保留"添加设备""知道了" |
| `confirm_relay(item, allow)` 去掉线路参数 | `Backend.confirmRelay(item, allow:)`、`AppController.confirmRelay` 去掉 `via`；`FakeBackend` 一次同意对所有慢速线路有效 |
| 配对：加入方立即成功，接纳方收到确认才算（5.3） | 添加设备页配对中只显示转圈和"正在添加"（删掉 60 秒进度条和 `pairJoinWaiting`）；两台都收到 `Paired` → "已添加'X'"并关页面 |
| 清除数据换新身份 | `resetDataAndRestart` 先单独删 `identity.key`，再逐项删其余内容，个别占用中的文件不让整个重置失败；核心库发现数据库不在而密钥还在时也会换新身份 |

测试：`test/app_test.dart` 的 'my link to the other devices'（只剩被移除）和慢速线路"一次同意对换线路仍有效"；`rust_mapping_test.dart` 去掉 `leaving`。
桥接层按 `docs/app-toolchain.md` 用 `flutter_rust_bridge_codegen generate` 重新生成。

### 成员模型变化（核心 c29b497，2026-11-16；已被上一节取代，留作记录）

接口变化与应用的处理：

| 核心库变化 | 应用 |
|---|---|
| `Circle.leaving: bool` | 桥接 `FbCircle.leaving` → `Circle.leaving`；时间线顶部常驻提示，发送框和"添加文件"拒绝发送（提示条） |
| 删除 `not_synced` | 文案 `errNotSynced` 删除 |
| 新增仅事件错误码 `not_recognized`、`member_forked`（message 里带设备 id 前 10 位十六进制） | `AppController.alert`（`CircleAlert`：`RemovedAlert` / `NotRecognizedAlert` / `ForkedAlert`）→ 时间线顶部提示条（`_CircleBanner`）；`member_forked` 按前 10 位匹配成员，匹配到就给"一步移除" |
| `join` 等到对方确认接纳才返回（最多 30 秒） | 加入页显示 30 秒进度条和"正在等另一台设备确认，最多需要半分钟。请在那台设备上点「允许」。" |
| `respond_pairing_wait` 确认最多等 30 秒 | 原有"正在等待对方完成"不变 |
| `remove_member` 先尝试同步（最多约 5 秒）再生效 | `ui/devices/remove_device.dart`：不可关闭的"正在移除「X」…"对话框 → "已移除「X」"或错误提示（兜底"没能移除这台设备，请稍后再试。"） |

新状态文案（`app_zh.arb` / `app_en.arb`）：

| 键 | 中文 | English |
|---|---|---|
| `leavingBanner` | 这台设备正在和你的其他设备断开。等它们知道后就会完成，这期间不能发送新内容。 | This device is being disconnected from your other devices. It finishes once they have heard about it; until then nothing new can be sent. |
| `composerLeaving` | 正在断开，暂时不能发送。 | Disconnecting, so nothing can be sent right now. |
| `removedBanner`（按钮"添加设备""知道了"） | 这台设备已不再和你的其他设备连在一起。它上面已有的内容都还在。想继续用，就在另一台设备上把它重新添加进来。 | This device is no longer linked with your other devices. Everything already on it is still here. To keep using it, add it again from one of your other devices. |
| `notRecognizedBanner` | 你的其他设备不再认识这台设备了。请把它重新添加一次：在另一台设备上点「添加设备」。 | Your other devices no longer recognise this one. Add it again: tap "Add a device" on one of your other devices. |
| `forkedBanner` / `forkedRemove` | 「X」的记录和你的其他设备对不上。为了安全，建议把它移除，然后重新添加。/ 移除「X」 | The records of X do not match what your other devices have. To be safe, remove it and add it again. / Remove X |
| `removing` / `removedDone` | 正在移除「X」… / 已移除「X」 | Removing X… / X removed |
| `errRemoved` / `errNotRecognized` / `errMemberForked` / `errRemoveFailed` | 提示条用的短句（见 arb） | same |

界面上没有"离开"入口（只有在别的设备上移除这一条路），所以 `leaving` 只会在核心库自己进入该状态时出现。
测试：`test/app_test.dart` 组 'my link to the other devices'（被移除、不再认识、记录对不上一步移除、断开中拒绝发送）；
测试钩子 `--remove-peer-after=S`（S 秒后移除第一个已连接成员，截图 `after-remove`），监听 `leaving=` 变化（截图 `leaving`）和提示（截图 `alert`）。

Windows 回归（2026-11-16，核心 c29b497 / 8f1b10f）：`e2e_windows.ps1` 两阶段 PASS（120 MB 38.6 MiB/s——带钩子的是 debug 构建，
不能和 release 比；1 GB 准备 879 ms；B 被强杀重启后 19 s 收完剩余约 750 MB，重启到恢复传输约 1–2 s）；`-Policy offline -SkipResume` PASS；
`e2e_cli_gui.ps1` PASS；进程内 `rust_backend_e2e_test.dart`（release DLL）PASS，120 MB 221 MiB/s；`flutter test` 全部通过。
双实例移除：A 在 B 在线时移除 B，`remove_member` 21 ms 返回；B 约 0.5 秒处于 `leaving`，随后收到 `removed_from_circle`，
显示被移除提示，原有内容保留。真实截图：`app/docs/screenshots/real-membership-leaving-zh.png`、`real-membership-removed-zh.png`、
`real-membership-remover-zh.png`（A 侧，B 的条目作者显示"已移除的设备"）。
**手机未回归**（本轮只做 Windows）：手机上仍是上一轮的带钩子 APK；Play 保护弹窗待用户本人处理，之后重装默认 APK 并补跑 `android_followup.ps1`。
`not_recognized`、`member_forked` 只有组件测试，真实核心库上没造出来（需要分叉或旧成员证明）。

**待验证**：同一设备圈里不同设备选不同中转（每台设备把自己的中转地址告诉其他成员）是否能互通——没有测过，界面上既不暗示"必须一致"也不暗示"可以随意混用"；真实核心库上"不允许"时文件在中转路径上等待、`confirm_relay(false)` 后线路变快自动开始——同一台电脑上造不出中转路径，留到有真实跨网络环境（或核心库测试钩子）时测；`iroh 公共` ↔ `自定义` 切换后重新连上（自定义需要一台真实中转）。

## 4. 运行、测试、截图

每条命令前先加载环境（`. D:\pro\anysend\scripts\env.ps1`）。以下都在 `app/` 下执行。

```powershell
flutter pub get
# 本机没开"开发者模式"时，插件列表变化后 pub get 会报 symlink 错误，执行一次下面的脚本再 pub get：
powershell -File tool\link_windows_plugins.ps1

flutter analyze
flutter test                       # 组件测试 + 映射单元测试；端到端测试在没有 FB_BRIDGE_LIB 时跳过

# 端到端（两个真实节点在同一进程里，约 2 秒）：
cd rust; cargo build --release; cd ..
$env:FB_BRIDGE_LIB = "$PWD\rust\target\release\ferrybeam_bridge.dll"
flutter test test\rust_backend_e2e_test.dart
cd rust; cargo test --lib          # 桥接层：DPAPI / KEK 封装往返、已知文件夹

# 改了 rust/src/api 下的接口后重新生成绑定（codegen 版本必须与 pubspec 中一致：2.13.0）
flutter_rust_bridge_codegen generate
# 改了 arb 后
flutter gen-l10n

# Windows
flutter build windows --debug
build\windows\x64\runner\Debug\ferrybeam.exe [启动参数]
powershell -File tool\build_test_hooks.ps1 # 端到端脚本要用带测试钩子的包（build\hooks\），见下
powershell -File tool\e2e_windows.ps1      # 两个实例互传 + 断点续传，见下

# Android（arm64；cargokit 在 debug 下还会顺带编 x86 / x86_64）
flutter build apk --debug --target-platform android-arm64     # 约 2 分钟（Rust 已缓存时）
flutter build apk --release --target-platform android-arm64   # 约 3.5 分钟，52 MB
adb -s <序列号> install -r build\app\outputs\flutter-apk\app-debug.apk
# 带钩子的包是独立应用 app.ferrybeam.dev；Kotlin 类仍在 app.ferrybeam 包里，要写全类名
# （写 `.MainActivity` 会被展开成不存在的 app.ferrybeam.dev.MainActivity）
adb -s <序列号> shell am start -n app.ferrybeam.dev/app.ferrybeam.MainActivity --es fb_args "--open=diagnostics"
```

### 启动参数

**只有"带测试钩子"的构建才认这些参数。** 开关是编译期的 `--dart-define=FB_TEST_HOOKS=true`（`lib/dev/flags.dart` 的 `kTestHooks`），
默认关闭；`tool/build_test_hooks.ps1` 构建带钩子的 Windows debug 包（`build\hooks\windows\`；`-WindowsRelease` 另出 release 包
`build\hooks\windows-release\`，测速用）和 Android release 包（`build\hooks\app-release-hooks.apk`，另附一个不带钩子的
`app-release-default.apk` 供对照，真机脚本只对它做静态检查、不安装）。**带钩子的包不能发给用户。**
**Android 上带钩子的包是独立应用 `app.ferrybeam.dev`**（"FerryBeam Dev"，琥珀色图标），见第 8 节"Android 测试包"。
注意 Windows 的 **debug** 包里 Rust 核心也是 debug 编译（cargokit 只在 release / profile 时加 `--release`），搬数据比 release 包慢得多。

- 不带钩子的构建：只认 `--minimized`（开机自启项用，只决定启动时是否显示窗口，不涉及数据和网络）。
  Dart 侧 `LaunchOptions.parse` 直接返回；`FakeBackend`、`TestHooks`、自截图的分支都由常量 `kTestHooks` 守护，被 AOT 编译整体去掉；
  环境变量 `FERRYBEAM_DATA_DIR` / `FERRYBEAM_BACKEND` 也不读。
  Android：`BuildConfig.FB_TEST_HOOKS`（`build.gradle.kts` 从 Flutter 传给 Gradle 的 `dart-defines` 里解出）为 false 时 Kotlin 不读 `fb_args`，
  只记一条 `ignoring launch options`；Dart 侧也不调用该通道方法。
  Windows runner：`runner/CMakeLists.txt` 从 `generated_config.cmake` 的 `DART_DEFINES` 里识别该开关并定义 `FB_TEST_HOOKS`；
  未定义时 `--data-dir` 不能绕过单实例，`--window=` 也不认。
- 带钩子的构建：Windows 走命令行，Android 走 intent extra `fb_args`（按空白分割，参数值不能含空格）。

如何确认"去掉"而不是"不生效"：在 release 产物里搜只有钩子代码才有的字符串（`FB_TEST`、`auto-accept`、`send-generated`、`ticket-out`、
`test-log`、`TestHooks`、`FakeBackend`）。默认 APK 的 `libapp.so` 和 Windows release 的 `data/app.so` 里一个都没有，带钩子的 APK 里全部存在
（`android_followup.ps1 -Phases security` 自动做这个检查）。

| 参数 | 作用 |
|---|---|
| `--minimized` | 启动后不显示窗口，只在托盘（开机自启项使用） |
| `--locale=zh\|en`、`--theme=light\|dark` | 覆盖系统语言 / 主题 |
| `--tab=0\|1\|2` | 首屏：时间线 / 设备 / 设置 |
| `--open=diagnostics\|add` | 启动后打开连接诊断页 / 添加设备 |
| `--backend=fake`（或环境变量 `FERRYBEAM_BACKEND=fake`） | 用 FakeBackend 做演示 / 截图；默认是真实核心库 |
| `--script=off` | 关闭 FakeBackend 的自动演示脚本 |
| `--data-dir=PATH`（或 `FERRYBEAM_DATA_DIR`） | 用另一个数据目录跑独立节点，收到的文件在 `PATH\files\received\<作者>-<序号>\`；Windows 上同时**跳过单实例**（`main.cpp`），所以同一台电脑可以开两个实例互相配对 |
| `--device-name=NAME` | 首次启动时的设备名 |
| `--shot=<png>`、`--shot-delay-ms=N`、`--quit-after-shot` | 应用把**自己渲染的画面**写成 PNG（不截屏幕） |
| `--window=WxH` | 仅 Windows：窗口逻辑尺寸 |

以下全部只在带钩子的构建里有效。测试钩子（`lib/dev/test_hooks.dart`，每一步打印 `FB_TEST …` 行到调试输出 / logcat，`--test-log=PATH` 另写一份）：

| 参数 | 作用 |
|---|---|
| `--ticket-out=PATH` | 启动后生成一张配对票据（文字票据，10 分钟）写到文件 |
| `--join=TICKET` / `--join=@PATH` | 启动后用票据配对（调 `pair`；参数名和日志里的 `joining` / `joined in N ms` / `join failed` 没有改，脚本在等这些行） |
| `--auto-accept` | 配对请求弹框 1.5 秒后自动允许。**只在同时给了 `--data-dir` 时生效**，正常安装永远不会自动允许。2026-11-19 起只有“文字票据 + 本机已有其他设备”才会有请求；不管有没有问过，出票据的一方配对完成时都会记一行 `pairing accepted`（另有 `paired with <名字>`），脚本照旧等这一行 |
| `--auto-download` | 收到的文件若停在"未下载"就自动 `download`；被问"是否走中转"时回答"是" |
| `--send-text=TEXT`、`--send-file=PATH`（可多次） | 等到有成员连上后发送；默认发给所有设备 |
| `--send-to=NAME\|ID` | 上面几项（含 `--send-generated`）只发给这一台设备（设备名，或设备 ID / ID 前缀）；找不到就不发并记一行 |
| `--log-timeline` | 每出现一条新的时间线条目打一行日志（含本机经分享菜单发出的） |
| `--shot-dir=DIR` | 在里程碑（收到配对请求、已配对、收到内容、下载完成、已发送）自截图 |
| `--autostart=on\|off` | 像设置页开关一样写 / 删自启注册表项，并打印读回结果 |
| `--policy=default\|direct_only\|offline` | 启动后（配对、生成票据之前）把中转策略改成这个；`direct_only` 是这个参数自己的叫法，对应"文件经慢速线路：不允许"（核心 `slow_files = never`） |
| `--send-delay=S`、`--send-rounds=N`、`--send-interval=S` | 成员连上后先空闲 S 秒再发文件；共发 N 轮，轮间隔 S 秒（观察空闲连接的路径） |
| `--send-generated=NAME:MiB:SEED` | 在临时目录生成确定性测试文件再发送；电脑上用 `dart run tool/make_test_file.dart <路径> <MiB> <SEED>` 生成同样内容核对哈希 |
| `--log=DIRECTIVES` | 追加日志指令（如 `iroh=debug,ferrybeam_core=debug`）；日志总在 `<数据目录>/logs/ferrybeam.log`（`--log-file` 已删除，端到端脚本改为读这个文件） |
| `--save-received-to=DIR` | 每个下载完成的文件都走一遍"另存为"（`FileActions.save`：原生复制、写"来自网络"标记、记为已保存），保存对话框的答案由 `DIR\<文件名>` 代替（`RealPlatformServices.testSaveDir`，只在带钩子的构建里生效） |
| `--open-received=NAME`（可多次） | NAME 下载完成后像点一下文件卡片那样打开它（`FileActions.open`） |
| `--dialog-choice=NAME=reveal\|save\|cancel\|free\|keep`（可多次） | 上面两步给 NAME 留下对话框时（程序文件提示、"这里打不开"、大文件保存后的"从 FerryBeam 删除？"），截图后按这个回答；没给就一直开着 |
| `--reset-after-downloads=N` | 完成 N 个下载（及上面的步骤）后，像恢复页的按钮那样"清除本机数据重新开始"（`resetDataAndRestart`），并记下之前之后收到的文件数；`0` = 启动后立即 |

### 本机双实例端到端：`tool/e2e_windows.ps1`

两个实例各用 `%TEMP%\fb-e2e-windows\A|B` 作数据目录：A 写票据并自动允许、发文字和两个文件（3 MB、120 MB）；
B 用票据加入、发文字和一个 2 MB 文件；双方 `--auto-download`。第二阶段：先关掉两个实例，A 重启并发一个 1 GB 文件，
B 上线开始接收，`.fbpart` 超过 30% 时强杀 B、再启动 B，等它续传完成。最后对全部文件比 SHA-256，打印 `RESULT: PASS/FAIL`。
`-SkipResume` 跳过第二阶段，`-Keep` 保留测试数据，`-Policy offline` 让两端在配对前切到仅局域网。截图在 `%TEMP%\fb-e2e-windows\shots`。

### 命令行端 ↔ 图形端：`tool/e2e_cli_gui.ps1`

命令行端（默认 `target\release\ferrybeam.exe`）以 `run` 常驻，`ticket` 出票据；图形端 `--join=` 加入，命令行端 `requests` / `accept`；
然后双方各发一段文字和一个文件（25 MB / 30 MB），比 SHA-256。

两个脚本按 `<数据目录>\files\received\<作者>-<序号>\<名字>` 找收到的文件和 `.fbpart`。

### 收到的文件（Windows）：`tool/e2e_windows_files.ps1`

两个实例，A 发 `hello.txt`、`tool.exe`（系统 `charmap.exe` 的副本，万一被运行会留下名为 `tool` 的进程）、`data.fbnoapp`（没有程序能打开的类型）、
`pack.zip`（默认程序是资源管理器，打开后脚本能找到并关掉那个窗口）、120 MB 的 `big.bin`。B 用上面的钩子：全部"另存为"到 `%TEMP%\fb-e2e-files\saved`；
打开 `tool.exe`（应出现我们的提示，回答"在文件夹中显示"）、`data.fbnoapp`（应出现"这里打不开"，回答取消）、`pack.zip`（应直接打开）；
`big.bin` 保存后回答"从 FerryBeam 删除"。然后检查：收到的文件和保存的副本都带 `Zone.Identifier = ZoneId=3`、发送方原件不带；副本哈希一致；
`tool` 进程从未出现；资源管理器打开了 B 的收到目录和 `pack.zip`（检查后关掉这些窗口，只关路径在测试目录下的）。
再以 `--tab=2 --shot=` 给设置页的存储空间截图；最后 `--reset-after-downloads=0` 重新开始，确认收到的文件被删光、保存的副本还在。
每一步都有一行 `ok` / `FAIL`，最后 `RESULT: PASS/FAIL`；`-Keep` 保留测试数据。

### Windows 原生代码的单元测试：`tool/test_windows_native.ps1`

用 VS 生成工具的 `cl` 单独编译 `windows/runner/file_safety.cpp` 和 `windows/runner/test/file_safety_test.cpp`（不需要 Flutter），
检查危险类型判断（任务要求的每个扩展名、大小写、伪装成 `invoice.pdf.exe` 的、目录名带点的）、有没有默认程序、"来自网络"标记的写入 / 读回 / 覆盖 / 失败返回。

### 手机补测：`tool/android_followup.ps1`

手机解锁、连上与电脑同一个 Wi-Fi 后一条命令跑完（约 25 分钟），也可用 `-Phases` 只跑其中几段
（用 `powershell -Command "& '.\tool\android_followup.ps1' -Phases speed,p2w"`，见 app-toolchain #24）。

**手机上只安装和操作 `app.ferrybeam.dev`**（带钩子的测试包，见第 8 节"Android 测试包"）：`pm clear` / `pm grant` / `am start` /
`am force-stop` / logcat 都只对它，脚本开头检查包名不是它就退出，安装前用 `aapt2` 核对 APK 的包名，`adb install` 180 秒没返回
（可能是 Google Play 保护机制的弹窗，只能由机主选择）就停下、不点任何东西。正式包 `app.ferrybeam` 从不安装、清除或启动。

收到的文件在应用内部，电脑读不到（release 包不能 `run-as`），所以手机一侧以 dev 包测试钩子的日志为准：
`FB_TEST download progress <名字> received=… total=… rate=… via=…`（每个文件在本进程的第一条带 `first`，之后最多每秒一条）
和 `FB_TEST download done <名字> size=… elapsed_ms=… MiB/s=… via=… transfer_ms=… transfer_MiB/s=… verify_ms=… sha256=… saved=…`
（`sha256` 由钩子在后台 isolate 里读文件算出；`transfer_*` 从本进程看到的第一个字节算起，不含等待开始下载的时间）。
电脑一侧按 `saved=` 的路径自己算 SHA-256（不依赖钩子）；续传时何时强杀 Windows 实例也看它自己钩子日志里的 `download progress`
（`.fbpart` 的大小不可靠：Windows 枚举写入中的文件时给的是旧大小，曾因此等到传完都没强杀）。

| 阶段 | 内容 |
|---|---|
| `security` | 正式 APK 只做静态检查：包名是 `app.ferrybeam`、`libapp.so` 里没有钩子字符串、dex 里有只在 `FB_TEST_HOOKS=false` 时才编进去的 `ignoring launch options`（dev 包里没有）；**不装到手机上，正式包在真机上的行为不验证**（会覆盖机主的包）。分享入口在 dev 包上测（同一段代码）：`file://`、本应用的 `androidx-startup` 提供者、本应用的 FileProvider 三个都要被拒 |
| `pair` | 清空 dev 包数据 → Windows 出票据 → 手机 `fb_args --join=` 加入 → 双向文字 |
| `speed` | 两端都是普通日志级别；`-SpeedExes` 里每个 Windows 包各测：Windows → 手机、手机 → Windows 各 `-SpeedRuns` 次（默认 3，取中位数）、`-SpeedMiB`（默认 120）；记录路径、发送前算哈希的耗时 |
| `flap` | 两端开 `iroh=debug,ferrybeam_core=debug`；空闲 330 秒后发 40 MiB，再每 60 秒发一次共 3 次，统计手机上"是否走中转"询问次数，核对 3 次哈希 |
| `p2w` | 手机生成 110 MiB 确定性文件发给 Windows，电脑重新生成后比哈希；手机只在上传时前台服务仍在 |
| `resume` | Windows → 手机 300 MiB，日志里收到过 90 MB 时 `am force-stop`，重启后续传完成（记录重启后第一条进度的字节数，判断是续传还是重来）；再反向，手机 → Windows 300 MiB，Windows 日志里收到过 90 MB 时强杀 Windows 实例，要求强杀时未传完、重启后第一条进度字节数大于 0、哈希一致。`resume_w2p` / `resume_p2w` 只跑一个方向 |
| `offline` | 清空 dev 包数据，两端 `--policy=offline` 全新配对（票据只带直连地址），双向文字和 30 MiB 文件 |
| `cli` | 清空 dev 包数据，命令行端常驻进程与手机配对，双向文字与 25 MiB 文件 |

结果写在 `%TEMP%\fb-android-followup\summary.txt`（每项 `RESULT … PASS/FAIL`），筛过并给公网地址打码的日志复制到
`app/docs/evidence/android-followup/`。结束时 `pm clear app.ferrybeam.dev`（收到的测试文件随之删除）并重新授予通知权限；dev 包留在手机上。

### 蓝牙真机检查：`tool/ble_e2e.ps1`、`tool/ble_pair.ps1`

Windows 带钩子的包与手机上的 dev 包在中转关闭的情况下只靠蓝牙互通（设计见 `docs/ble-design.md`）。先用 `build_test_hooks.ps1` 构建，两边打开蓝牙。

- `ble_e2e.ps1`：清空 dev 包数据、授予蓝牙权限 → 配对 → 双向文字 → 文件（默认 1 MiB，比哈希），打印电脑端看到的路径（应为 `addr=ble`）和速度。
  参数：`-Direction both|w2p|p2w`（文件方向，默认 `both`）、`-MiB`（文件大小）、`-SkipInstall`（不重装 APK）。
- `ble_pair.ps1`：只做配对与文字。
- 要求手机没有网络（关 Wi-Fi、无 SIM），否则测的不是蓝牙；`ble_e2e.ps1` 第一行报告手机有没有 Wi-Fi 地址。
- 只操作 `app.ferrybeam.dev`，不改系统设置。手机序列号写在脚本里（`ble_e2e.ps1` 可用 `-Serial` 改）。

### macOS 上的端到端脚本：`tool/build_test_hooks.sh`、`tool/e2e_mac_android.py`

在 macOS（以后 Linux 也可）上构建 Android 包，并让"电脑 ↔ Android 手机"互传。手机只通过 adb 操作 `app.ferrybeam.dev`
（2026-11-16 改为 dev 测试包，同时改为从 dev 包的钩子日志取收到文件的大小和 SHA-256；`e2e_ios.py` 的 Pixel 一侧同样。**改后未在 Mac 上运行，未验证**）。

```bash
app/tool/build_test_hooks.sh            # → build/hooks/app-release-default.apk、app-release-hooks.apk（约 1–2 分钟，Rust 已缓存时）
python3 app/tool/e2e_mac_android.py                      # 电脑端是 Mac 应用（默认 build/hooks/macos/FerryBeam.app）
python3 app/tool/e2e_mac_android.py --peer cli --cli target/release/ferrybeam   # 电脑端换成命令行端
python3 app/tool/e2e_mac_android.py --stages files,resume_p2m                   # 只跑几段（files / resume_* 会自动带上 pair_m2p）
```

- `build_test_hooks.sh` 在 macOS 上自己加载 `scripts/env-macos.sh`；先检查 `dart compile kernel` 能不能用
  （Flutter SDK 带着 macOS 隔离标记时 cargokit 会在 Gradle 里卡很久后失败，见下）。
- 脚本只用 Python 标准库。Mac 应用的启动方式集中在 `GuiPeer._argv`：`--mac-launch exec`（默认，直接执行包内二进制）或 `open`（`open -n -a … --args`）。
- 阶段（默认全跑，按此顺序）：

| 阶段 | 内容 |
|---|---|
| `pair_m2p` | 清空手机应用数据；电脑出票据（`--ticket-out` / 命令行端 `ticket`），手机 `--join=` 加入；双向文字 |
| `files` | 电脑 → 手机随机文件、手机 → 电脑确定性文件（`--send-generated`，电脑用同一算法重新生成），比 SHA-256 |
| `resume_m2p` | 电脑 → 手机；手机收到 25% 时 `am force-stop`，重启后必须续传完成；检查重启后 `.fbpart` 是保留还是重来；SHA-256 |
| `resume_p2m` | 手机 → 电脑；电脑收到 25% 时强杀（SIGKILL），重启后续传完成；同上 |
| `pair_p2m` | 反方向配对：手机用独立 `--data-dir` + `--auto-accept` 出票据，新的电脑实例加入；双向文字 |
| `security` | 默认 APK 只做静态检查（包名、`libapp.so` 无钩子字符串、dex 里有 `ignoring launch options`），不安装；dev 包上检查拒绝 `file://` 与本应用的两个提供者的分享（与 `android_followup.ps1` 共用逻辑 `android_security`） |

- 每次传输记录实际路径（钩子日志的 `via=direct|relay`、命令行端的 `done_path`）、速度和两端的连接状态变化；
  `summary.txt` 每段一行 `RESULT <阶段>: PASS|FAIL (用时; path …)`，另有 `summary.json`；筛过并打码公网地址的日志在 `<work>/evidence/`（`--evidence` 可改）。
- 默认文件 2 MiB、续传 4 MiB、每步超时 600 秒，是按**跨网络只能走 iroh 公共中转（实测 23–66 KiB/s）**定的；能直连时用 `--file-mb 20 --resume-mb 30`。
- 票据：3fc34c9 之前，节点刚启动时出的票据**没有中转地址**（见下"已知问题"第 1 条，已在核心库修复）。
  脚本默认（`--ticket-relay patch`）在缺中转地址的票据里补上出票方日志里报告的 home relay，并在结果里写明 `WORKAROUND`；
  修复之后票据应自带中转地址，补丁不再触发（以 `summary.txt` 里有没有 `WORKAROUND` 为准）；`--ticket-relay off` 原样使用。
  `--ticket-drop-direct` 是诊断开关：去掉票据里的直连地址，只走中转。
- 结束时删除手机 `Download/FerryBeam` 里本次的票据文件、`pm clear app.ferrybeam.dev` 并重新授予通知权限（`--keep` 保留）。`--finish-with-default`（装回正式包）已删除。

**实测（2026-11-16，Mac 在公司内网 10.22.x，手机 Pixel 8 在访客 Wi-Fi 192.168.243.x）**：两端始终只有中转路径，没有打洞成功的直连。

| 阶段 | 命令行端 ↔ 手机（13:03 一轮） | Mac 应用 ↔ 手机（13:19 完整一轮，c91ffdc 的带钩子包） |
|---|---|---|
| `pair_m2p` | PASS（补中转后），加入 1.0 秒 | PASS（补中转后），加入 1.7 秒 |
| `files` 2 MiB | PASS，电脑→手机 26 KiB/s、手机→电脑 45 KiB/s，均 relay | PASS，电脑→手机 44 KiB/s、手机→电脑 27 KiB/s，均 relay |
| `resume_m2p` 4 MiB | PASS，强杀时 1.25 MiB，重启后 63 秒完成 | PASS，强杀时 1.25 MiB，`.fbpart` 保留（续传），重启后 73 秒完成 |
| `resume_p2m` 4 MiB | PASS，强杀时 1.25 MiB，重启后 91 秒完成 | PASS，同上续传，重启后 75 秒完成 |
| `pair_p2m` | **FAIL**（2/2），`pairing_unreachable`；`--ticket-drop-direct` 后 PASS | **FAIL**（2/2）；`--ticket-drop-direct` 后 PASS |
| `security` | — | PASS：默认 APK 无钩子字符串、`fb_args` 被忽略、2/2 分享被拒 |

哈希全部一致。命令行端那一轮还没有"续传检查"（`.fbpart` 是否保留），是之后加的。

已知问题（测试工程师发现并报主管；第 1、2 条已在核心库 3fc34c9 修复，修复后的真机复测结果以主管那一轮 e2e 为准，本节不重复记录）：

1. **刚启动时出的票据没有中转地址**（**已修复，3fc34c9**）：原因是 `Node::create_pairing_ticket` 取的是当时的 `endpoint.addr()`，
   节点启动后约 0.5–3 秒才连上 home relay。现在 `create_pairing_ticket` 是 async：先等连上自己的中转，最多等到网络开始工作
   （节点启动 / 策略变更 / `network_changed`）后 `Tuning::ticket_relay_wait`（5 秒）；过了这个时刻立即返回；`Offline` 策略不等。
   桥接层用 `node.block_on(...)` 调它（在 flutter_rust_bridge 的工作线程上，不阻塞界面）；命令行端 `ticket` 同样等待。
   ~~待做：显示二维码期间如果 `relay_url` 从无变有，自动刷新票据和二维码。~~（2026-11-19 起二维码每 30 秒自动换一张，新票据带上当时的中转地址，不再需要。）
2. **反方向配对在"单向可达"的网络里失败**（**已修复，3fc34c9**）：电脑（公司网）发往手机局域网地址的 UDP 能到达手机，回程不通。
   根因在 iroh 1.4.1：没有选中路径时握手包发往所有已知地址，对方只在第一个到达的包所在路径上应答，握手卡在这条路径上直到拨号超时。
   现在 `join` 先只用中转拨号，`Tuning::pairing_relay_head_start`（5 秒）后再加直连地址，先连上的为准；加入方不再记住票据里的直连地址，
   只记走通的路径。代价：票据里有中转地址时，同一局域网的配对也先走中转（之后由 iroh 升级到直连）；中转不通（例如没有外网）时
   要等满 5 秒才试直连地址。票据里没有中转地址（`Offline` 策略）时照旧直接拨直连地址。
3. Flutter SDK（Homebrew cask）带 `com.apple.quarantine` 时 `dart compile kernel` 被系统拒绝（"library load disallowed by system policy"），
   cargokit 无法构建 Rust 库；用户同意后已去掉该标记。`build_test_hooks.sh` 会先检查并给出提示。

### iOS 端到端脚本：`tool/e2e_ios.py`

两台真机 / 实例之间的端到端，至少一方是 iPhone。只用 Python 标准库；工具函数（票据解析、确定性文件、打码、Android 的 `Phone`）
从 `e2e_mac_android.py` 导入，那个脚本没有改，Mac ↔ Android 仍用它。

```bash
app/tool/build_test_hooks_ios.sh                          # → build/hooks/ios/Runner.app（dev 风味，带钩子）、build/hooks/ios-default/Runner.app（正式）
python3 app/tool/e2e_ios.py --combo mac-ios               # Mac dev 包 ↔ iPhone dev 包（默认）
python3 app/tool/e2e_ios.py --combo ios-android           # iPhone ↔ Pixel（还没实跑）
python3 app/tool/e2e_ios.py --combo mac-ios --stages files,resume_ba --skip-install
python3 app/tool/e2e_ios.py --combo mac-mac               # 本机两个 Mac 实例，只用来检查脚本的阶段逻辑
```

- `--combo A-B`：A 先出票据。各方向都用 `--send-generated` 发确定性文件，接收方的文件取回后与本地重新生成的比 SHA-256。
- 阶段：`pair_ab`（A 出票据 + `--auto-accept`，B 加入，双向文字）、`files`（双向 2 MiB）、`resume_ab` / `resume_ba`（4 MiB，
  接收方收到 25% 时强杀、重启后续传完成，并检查 `.fbpart` 是保留还是重来）、`pair_ba`（B 用新实例出票据，新的 A 实例加入）、
  `security`（手机一方的正式包：钩子字符串、忽略启动参数；放在最后，跑完手机上留着正式包）。
- iPhone 一方用 `xcrun devicectl`：`device install app`、`device process launch <bundle> -- <参数>`、`device process terminate`、
  `device copy from`（测试日志、票据、收到的文件）、`device info files`（`.fbpart` 大小）、`device info lockState`。
  每个实例用容器里独立的数据目录 `Library/e2e-<时间>-<角色>-<实例>`（不在"文件"App 里可见；iOS 没有 `pm clear`，
  卸载又可能连带去掉对开发者的信任，所以不靠清数据）；路径都写成容器内相对路径，由 dev 包按 `NSHomeDirectory()` 解析。
- 结果：`<work>/summary.txt`（每段 `RESULT <阶段>: PASS|FAIL (用时; path …)`）、`summary.json`；
  筛过并打码公网地址的日志在 `<work>/evidence/`（含 iPhone 的测试日志和核心库日志）。
- 默认 2 MiB / 续传 4 MiB；传输步骤上限 420 秒（中转下实测 60–160 秒），加入和文字 120 秒。

**踩过的坑（iPhone 16，iOS 27.2.1，devicectl 506.7）**

1. **不要用 `process launch --console`**：dev 包（release 构建）启动约 1 秒后被 SIGKILL（"App terminated due to signal 9"，2/2 复现），
   不带 `--console` 一直正常运行；而且 `FB_TEST` / `debugPrint` 的输出不进 `--console` 的 stdout（在设备 syslog）。脚本只读 `--test-log` 文件。
2. **不要用 `--terminate-existing`**：它在结束上一轮留下的实例时卡住过（iOS 工程师发现；不带这个参数重试立即成功）；
   同一时间段里，测试脚本对该应用数据容器的 `info files` / `copy from` 从某一刻起全部超时（16:56:41 起连续 14 次，每次 60 秒），
   而应用本身照常收发、`lockState` 秒回。脚本现在：启动前按进程列表结束这个应用的所有实例（自己的按 PID，别人的也结束并在日志里写明），
   先 SIGTERM、10 秒不退再 SIGKILL，确认进程列表里没有了再不带 `--terminate-existing` 启动；收尾时一定结束自己启动的实例。
   iOS 上一个应用同时只能有一个进程：对一个还在运行的应用再 `launch` 只会把它调到前台，**新参数不生效**，所以必须先确认旧实例已结束。
3. **每个 devicectl 调用都要有超时**，并且卡住就早失败：脚本里单个调用 15–90 秒（安装 240 秒），**连续 3 次超时整轮中止**（`DeviceUnresponsive`），
   调用之间至少隔 0.5 秒。iOS 工程师还遇到过正式包首次启动时 `launch` 超过 5 分钟不返回。
4. **锁屏**：`device info lockState` 的 `passcodeRequired=true` 就是锁着；锁屏时安装 / 启动失败，脚本以 "iPhone is locked" 停下，不重试。
   dev 风味在前台时关掉了自动锁屏（`isIdleTimerDisabled`，正式包不关）。
   **锁屏或应用不在前台时，devicectl 对应用数据容器的调用（`info files`、`copy from`）会一直不返回（推断，未复现）**：
   第二轮 16:56:41 起这类调用全部超时，同一时间应用靠后台执行时间仍在收文件（Mac 16:58:21 发完），其他人没有操作手机；
   iOS 工程师 17:13 看到应用像被挂在后台、手机疑似停在锁屏界面，17:15 之后同一容器的调用又都正常。
   **`lockState` 不能用来排除这种情况**：手机停在锁屏界面时它仍可能报 `passcodeRequired=false`。所以跑脚本时要保证
   FerryBeam Dev 一直在前台、手机不被人按锁屏；脚本遇到连续超时会中止（第 3 条），这时先看手机屏幕。
5. **devicectl 参数位置**：`-d`、`-j` 等选项要放在 `process launch <bundle>` 前面，`--` 之后的所有词都会传给应用。
6. **`copy to` 新建的目录应用写不进去**（Permission denied，iOS 工程师实测）：要推文件就放进应用自己建过的目录；本脚本不推文件，只用 `--send-generated`。
7. 同一部手机同一时间只能由一个人跑：两个人的 `launch` 会互相结束对方的实例。用之前先说一声。

**实测（2026-11-16，`--combo mac-ios`；Mac 在公司内网 10.22.x，iPhone 在访客 Wi-Fi 192.168.243.x，另有蜂窝接口）**：
iroh 在 iPhone 上报 "IPv4 address detected by QAD varies by destination"（出口地址随目的地变，打洞基本不可能），全程走 iroh 公共中转。
第一轮（16:47，b65e707 的 dev / 正式包；Mac 端是 `build/hooks/macos/FerryBeam.app`）6 个阶段全部 PASS，哈希全部一致：

| 阶段 | 结果 | 用时 | 路径与速度 |
|---|---|---|---|
| `pair_ab` | PASS | 11 秒 | Mac 出票据（带中转地址）、iPhone 加入 1.7 秒；双向文字（含中文）；两端都是 relay |
| `files` 2 MiB | PASS | 89 秒 | Mac→iPhone relay 26 KiB/s，iPhone→Mac relay 40 KiB/s |
| `resume_ab` 4 MiB | PASS | 121 秒 | 强杀 iPhone 时已收 1.25 MiB，`.fbpart` 保留（续传），重启后 69 秒完成；relay |
| `resume_ba` 4 MiB | PASS | 108 秒 | 强杀 Mac 时已收 1.25 MiB，`.fbpart` 保留，重启后 68 秒完成；relay |
| `pair_ba` | PASS | 14 秒 | iPhone 出票据（6 个直连地址，其中 2 个公网）、新的 Mac 实例加入 1.8 秒；relay |
| `security` | PASS | 20 秒 | 正式包 `App.framework/App` 钩子字符串 0/7（dev 包 7/7）；正式包带 `--data-dir --auto-accept --ticket-out --test-log --send-generated` 启动 15 秒后仍在运行，容器 `Documents` / `tmp` / `Library` 里没有这些参数产生的任何文件 |

第二轮（16:54，7b8529c 的 dev 包）`pair_ab`、`files` PASS 后在 `resume_ab` 卡住（上面第 2 条），已强停；**第二轮已作废，由主管最终轮替代**
（全部改动完成后主管用本脚本跑一次）。第 2、3 条的处理（按 PID 结束旧实例、不用 `--terminate-existing`、连续超时早失败）
只在假设备和 `--combo mac-mac` 上验证过，最终轮是它们第一次上真机。
`--combo ios-android`（iPhone ↔ Pixel）还没实跑。

### 路径观察（Windows 双实例，核心库路径防护之后）

两个实例（同一台电脑，`iroh=debug,ferrybeam_core=debug`）配对后空闲 330 秒，再每 60 秒发一个 40 MiB 文件、共 3 次：
整个 8 分钟里两端的同步连接一直报告 `direct`，没有 `PeerState` 变化，三次传输都是直连（约 91–95 MiB/s），没有"是否走中转"询问。
iroh 的路径事件（`iroh::_events::path::open / set_status / abandoned`）显示同一连接上有多个本机地址候选
（Hyper-V / WSL 虚拟网卡 172.x、192.168.29.x、192.168.227.x 与 Wi-Fi 192.168.1.103），被选中的路径不变，其余被设为 `Backup` 或放弃。
原始数据：`app/docs/evidence/windows-idle-paths-A.txt`、`windows-idle-paths-B.txt`（公网地址已打码）。

界面截图（假后端、真实字体）：`$env:FB_SHOTS="1"; flutter test test\screenshots_test.dart`，输出 `docs/screenshots/ux-*.png`（时间线三种连接状态与慢速线路条目、设置折叠 / 展开、添加设备两页，中英文 × 浅深色 × 宽窄屏）。不需要构建 Windows 包。

在 Mac 上按 iPhone / Mac 的样子出图（主题平台设为 iOS / macOS，系统字体，生成真实图片文件来显示图片气泡和网格）：
`FB_SHOTS=1 FB_SHOTS_DIR=<输出目录> flutter test test/screenshots_ui_test.dart`（默认输出 `build/shots`）。
时间线（中英 × 浅深）、往上翻后的"新消息"浮标、设备页、设备详情（他机 / 本机）、设置、高级设置、添加设备、配对请求、删除确认。
已知假象：测试渲染器里个别汉字（如"本""文""一"）显示成方块，字体本身有这些字，真机不会这样。

Android 截图用 `adb exec-out screencap -p`（只在 FerryBeam 处于前台时；存进仓库前裁掉状态栏）。
连接诊断页显示的日志已由核心库打码（公网 IPv4 后两段、全局 IPv6 后六组）。

注意：Windows 版是**单实例 + 关闭到托盘**。窗口关掉后进程还在，此时再启动只会把旧窗口唤出；
要真正退出用托盘菜单"退出"。调试时如果发现"启动没反应"，先看托盘 / 任务管理器里有没有旧进程。

## 5. 界面设计要点

- **颜色只留给状态**：结构性元素全部是"墨色 + 雾灰"，绿 / 琥珀 / 蓝 / 灰只表示直连 / 中转 / 蓝牙 / 离线，
  进度条颜色 = 字节当前所走的路径。令牌在 `theme/tokens.dart`（`FbColors` 明暗两套）。
- **`RouteGlyph`**：每种连接方式一个图形（2026-11-19 起四种）：两点一条实线 = 直连（局域网和公网直连不区分）；虚线经过一个空心圆（服务器）= 中转；
  虚线经过蓝牙标志 = 蓝牙；短线 + 远端空心点 = 离线。虚线一律表示"较慢"。
  主界面的文字仍然只有"已连接 / 已连接，速度较慢 / 未连接"（中转和蓝牙都是"速度较慢"），靠图形区分；
  设备详情页用一句话说明连接方式（直接连接、全速 / 通过服务器、较慢 / 通过蓝牙、设备在附近、较慢）；连接诊断里显示"直连 / 中转 / 蓝牙 / 离线"。
  形状本身携带信息，不依赖颜色。
- **对话**（点对点模型，2026-11-18，`docs/p2p-design.md` 12）：只有一台其他设备时首页直接是与它的对话（范围 `Scope.everything`，
  发给它）；两台及以上首页是对话列表——"所有设备"置顶，每台设备一行（平台图标带连接状态小圆点、名字、最近一条摘要和时间、未读数），
  已移除但还有消息的设备排末尾、置灰、标"已移除"，点开只读（发送框换成一句说明）。手机上点开的对话占满屏幕（不显示底栏），
  是推入"对话"标签自己的导航栈的一页（`home_page.dart`），所以有平台自己的返回：左上角返回、iPhone 从屏幕左缘滑动、Android 系统返回键
  （含预见式返回动画）都回到列表；看图和底部菜单用根导航，仍盖住整个屏幕。电脑宽屏下列表 264 宽（可拖动）在左、对话在右，默认打开"所有设备"。对话页顶部是设备名 + 连接状态（单台设备的对话用连接方式图形，见 `route_glyph.dart`；"所有设备"仍是圆点）
  （"所有设备"为"N 台设备在线"），点它进设备详情。发送框提示"发给「X」"/"发给你的所有设备"；没有其他设备时输入框不可用，
  右侧是"添加设备"。没有"选其中几台"。
- **发出消息的状态**：本机发出的每条消息卡片右下方一行小字。只发给一台：等待对方上线 / 已发出 / 已送达 / 未送达 /
  发送失败，文字和文件用同一套词（文件在对方拿到完整文件后才是"已送达"，传输中是"已发出"，2026-11-19 机主要求）；发给多台："已送达 2/3"（有到不了的再加"· 1 台未送达"），点开是每台设备的状态和送达时间（正在下载的显示进度）。
  已取消的（设备已移除、或送到前删了）不计入。同一批图片按每台设备最慢的那张合并显示一行。
- **删除**：菜单两项。"删除"只删这台设备上的，立即生效、不确认；"从所有设备删除"先确认。图片网格同样两项（"删除这 N 张图片" /
  "从所有设备删除这 N 张图片"）。
- **没有明确目标的入口**（系统分享进来、拖到窗口）：只有一台其他设备时拖放直接发给它，分享仍先确认（"发给「X」？"）；
  否则弹单选列表（"所有设备" + 每台设备及其连接状态），默认选中上次用的（跨重启保留）。粘贴的文件进当前对话的发送框，目标就是这个对话。
- **通知**：按对话各发一条（同一对话的相互替换），标题是发送设备名；`AppNotification.target` 带对话范围，`PlatformServices.notificationTaps`
  收到点击后打开那个对话。原生回传：Windows 托盘气泡被点（`NIN_BALLOONUSERCLICK`，`windows/runner/desktop_integration.cpp`）、
  Android 通知的 PendingIntent（`MainActivity.kt`：专用 action + 应用私有目录里的随机令牌，别的应用伪造的启动被忽略；应用被点开启动时由
  `takeNotificationTap` 补读）。目标只用来选对话，按不可信输入处理（`shell.dart` 的 `conversationFromTap`：只接受"所有设备"、
  唯一对话，或本机认识的设备 ID）。macOS / iOS：发通知时把 `target` 放进 `userInfo`，点击由 `UNUserNotificationCenterDelegate` 的 `didReceive` 经 `app.ferrybeam/desktop`
  （`macos/Runner/DesktopIntegration.swift`）/ `app.ferrybeam/ios`（`ios/Runner/AppDelegate.swift` 收、`PhoneIntegration.swift` 的
  `NotificationTaps` 转交）回传 `notificationTapped`；点通知启动应用时先存着，由 `takeNotificationTap` 补读（iOS 的通知代理在
  `didFinishLaunching` 里就设好，所以冷启动的点击也收得到）。只有本应用发的通知会到这个代理，所以不需要 Android 那样的令牌。
  2026-11-18 在 macOS / iOS 上编译通过，**真机和模拟器上的点击都还没测**。设备详情页有"发消息"，进入与它的对话。看图左右滑动限于当前对话的图片。
- **对话页的卡片**（2026-11-17 晚机主要求从聊天气泡改回，点对点改造保留）：所有设备都是用户自己的，所以不分左右，每条占满整行，
  长文字有足够宽度。收到的是实底卡片，本机发出的是描边卡片。宽屏左侧是 148 宽的"哪台设备 / 什么时间"栏，窄屏这一行在条目上方
  （本机写"这台设备"）。同一设备 5 分钟内连续的条目归为一组，只有第一条显示设备和时间。"…"在卡片里的最右侧；图片和网格靠左，
  "…"在同一行最右侧，和卡片的"…"对齐。宽屏时时间线和发送框限制在 960 宽居中。日期居中显示在条目之间。
- **长文字折叠**：文字在当前宽度下超过 12 行时，只显示前 8 行（末尾省略号）和下面的"显示全部"；点"显示全部"或点文字，
  打开单独一页（`timeline/full_text_page.dart` 的 `FullTextPage`）显示全文，可选择，右上角"复制"复制全文。不超过 12 行的照常显示、可直接选择。
- **发送方的进度**：别的设备从本机下载某个文件时（核心库的 `UploadProgress`，`AppController.uploads`），文件卡片下方每台在下载的设备一条
  进度条 +"正在发给 <设备> · 12 / 50 MB"，颜色是当前路径；收齐后投递状态（持久）变为"已送达"。中途断开的仍是"已发出"。直接显示成图片的，
  在图片底部有一条细进度条（几台同时下载时显示最慢的那台），收完后消失。对方没有自动下载（超过自动下载上限、
  或对方设置成手动）时，发送方什么都不显示，直到对方点下载。
- **图片**：本机有字节、不超过 50 MB 的图片直接显示图片本身（保持比例，最大 260×320，圆角，不显示文件名和大小）；
  同一批（同一设备、同一 batch）里能显示的图片 ≥ 2 张时排成网格（2 或 4 张两列，其余三列，最多 9 格，超出在最后一格显示"+N"），
  这批里的其他文件跟在网格后面照常显示卡片。还没到、下载中、失败、过大或读不出来的图片仍是文件卡片（带状态和进度）。
  点图片 / 格子打开看图器（从该图 Hero 放大）。网格的"…"只有"删除这 N 张图片"（一次确认）；单张图片的复制、保存、用其他应用打开
  在看图器里（顶栏的保存和"…"）。视频和其他文件仍是文件卡片。
- **提示条**（断开中 / 被移除、连不上服务器、空间不足）：手机上在对话列表顶部，其余情况在对话页顶部。
- **新消息浮标**：往上翻离开最新处（>120 像素）时当前对话有新消息到达（包括离线期间写的、按时间插在中间的），底部出现"↓ N 条新消息"；翻得很远（>1.5 屏）时出现"↓ 回到最新"；
  点了平滑回到最新。本机发出内容时自动回到最新。
- **字体**：Atkinson Hyperlegible Next（专门区分 0/O、1/l/I，适合肉眼核对设备 ID 和票据），
  ID / 票据用其等宽版；中文回落到系统字体。字体文件打包在应用里，不联网下载。
- 宽窄布局分界 760 逻辑像素（`FbShape.wideBreakpoint`）。
- **设备页**：每行点开设备详情页（iOS 设置二级页的样式）：名称、类型、连接状态及其白话说明、上次在线、设备 ID；
  本机可改名，其他设备可移除（原确认框）。行上不再有"…"。本机卡片保留设备 ID 显示（用户要求）。
  配对请求不再显示设备指纹。
- **添加设备（2026-11-19 重做：用户不选方向）**。一个页面，手机和电脑相同，不再有“从此设备邀请 / 加入另一台设备”两个标签，也没有按平台不同的默认项。
  自上而下：一句说明（`pairHowTo`：在两台设备上都打开“添加设备”，用其中一台扫描另一台的二维码，或复制配对码后粘贴到另一台）→
  本机的二维码 → 本机的文字配对码（只显示开头，后面是 `…••••••••`）和“复制配对码”→ 分隔线 →“扫描二维码”（有摄像头的平台）→
  粘贴框和“添加”。谁加入谁由核心库按两台设备的状态决定（`docs/core-api.md` 5.3），界面只调用 `pair(ticket)`。
  - **二维码和文字配对码是两张票据。** 二维码：页面开着时每 30 秒换一张（`AddDeviceView.qrEvery`），换下来的那张还能用约 30 秒（核心库给每张 60 秒）。
    文字配对码：页面打开时生成，10 分钟有效，9 分 30 秒时自动换新（`textEvery`）。没有倒计时，没有“更换配对码”按钮。
  - **文字配对码只显示一部分**：`visibleTicketPart` 只取前缀 `ferrybeam:pair:` 加其后最多 16 个字符，而且永远不取末尾 48 个字符——
    票据的一次性密钥在末尾 48 个字符之内（核心库 `ticket::SECRET_TAIL_CHARS`，`ticket.rs` 有单元测试）。完整的配对码从不渲染成界面文字
    （不是 `SelectableText`，也没有被遮住的隐藏文本），只在点“复制配对码”时进剪贴板。同一台设备先后两张配对码露出的部分是一样的（都是设备公钥的开头）。
  - **码什么时候失效**（2026-11-20 改，backlog D1）：只在页面销毁（离开添加设备页、配对成功后页面自己关掉）时调用 `voidPairingTickets()`，
    以及各自自然过期。应用离开前台（生命周期 `hidden` / `paused` / `detached`：手机进后台、桌面窗口被隐藏、最小化或被完全遮挡）时**不作废**：
    用户复制了文字配对码，正要去聊天软件里发给另一台设备。核心库只能一次作废全部票据，所以离开前台时什么都不作废——
    文字码和它的轮换照旧；二维码从页面上撤下、停止轮换（换下的那张至多 60 秒自然过期），二维码的位置显示转圈，
    回到屏幕上（`resumed` 或从 `hidden` 回到 `inactive`——Mac 窗口重新露出但没有焦点时只报后者）立即出一张新的二维码、恢复轮换。
    `inactive` 从 `resumed` 来（窗口失去焦点、下拉通知栏）时不动。已经在进行的配对不受影响。Windows 点关闭按钮收进托盘（`ShowWindow(SW_HIDE)`）时，runner 把 `WM_SHOWWINDOW` 交给了 Flutter
    （`flutter_window.cpp` 的 `HandleTopLevelWindowProc`），按引擎的行为应当报 `hidden`——**这一点没有在真实窗口上确认**；
    Dart 侧另留了一个入口：原生经 `app.ferrybeam/desktop` 调 `windowHidden` 时页面直接关闭（`PlatformServices.windowHidden`，目前没有原生代码发它）。
  - **配对进行中离开页面**（2026-11-23）：配对由 `AppController.pair` 发起并记在 `pairingInProgress`，离开页面不中断它；
    在它结束前再打开添加设备页，页面直接显示“正在添加”和转圈（扫码、添加按钮不可用），结束后关页面或显示失败原因。
    再调 `pair` 时返回正在进行的那一次，不会再起一次而得到 `pairing_busy`。
  - **失败原因**（2026-11-23）：本机没有网络、只能靠蓝牙时，`pairing_unreachable` → `pairJoinFailedBluetooth`（没联网，用蓝牙没找到对方：靠近、两边开蓝牙、对方停在添加设备页），
    `pairing_interrupted` → `errPairingInterruptedBluetooth`（蓝牙连接断了：靠近一些再试）；有网络时仍用 `pairJoinFailed`、`errPairingInterrupted`。
    `errPairingBusy` 改为“还有一次添加设备在进行中，请等几秒再试”。
  - **码被用掉就换新的**：核心库发 `TicketSpent(kind)`（对方用了码但没配成，例如两台都有设备组；或码被错误密钥作废）时，页面立刻换一张那一类的码。
  - **待办（L4，未做）**：“复制配对码”用的是普通剪贴板。Android 13+ 的剪贴板预览会把完整的码显示出来，Windows 的剪贴板历史 / 云剪贴板会保存它；
    要给这一处加“敏感内容”标记（Android `EXTRA_IS_SENSITIVE`、Windows 的三个排除格式、苹果平台的 localOnly / 过期），需要改原生代码。
  - **确认**：用码的一方从不询问。出码的一方只有在“对方用的是文字配对码，且本机已有其他设备”时弹“允许 / 拒绝”（原来的配对请求框）；
    二维码一律不问（核心库决定，应用不代答）。
  - **完成提示**：两台设备都会收到 `Paired` 事件（`PairedNotice`），外壳显示“已添加‘某设备’”（`pairAdded`），“添加设备”页自己关掉——
    不管是本机扫了别人还是别人扫了本机（以前对方加入后页面不会自动关闭）。
  - **错误文案**（`ui/format.dart` 按错误码取）：`both_in_circles` → `errBothPaired`；`already_paired` → `errAlreadyPaired`（“这两台设备已经连在一起了。”）；
    `pairing_busy` → `errPairingBusy`；原 `already_in_circle` 的文案已删。**注意**：机主拟的 `errBothPaired` 文案是“请先在其中一台的设置里选择
    ‘作为新设备重新开始’”，但设置里目前**没有**这一项（只有启动失败页有“清除此设备的数据，作为新设备重新开始”），所以现在写的是界面里已有的做法：
    在与其中一台相连的设备上把它移除，再添加。设置里加上入口之后改这一句即可。
  - `FakeBackend`：`pair` 在有其他设备时让对方加入本机、没有时本机搬去对方那里，都发 `Paired`；`pairError` 可指定失败的错误码，`pairDelay` 指定耗时；
    `simulatePaired` 模拟“别人用了本机的码”；`liveTickets` / `ticketsVoided` 供测试核对票据的生成、轮换和作废。
- **iPhone 外观**（`widgets/adaptive.dart`）：主题平台为 iOS 时，确认框是 iOS 警告框，开关是 iOS 开关，转圈是 iOS 菊花，选择列表用右侧对勾，
  配对请求是 iOS 警告框（标题、设备图标、说明、拒绝 / 允许）。Flutter 自带的 `.adaptive` 在 macOS 上也会变 iOS 样式，所以不用它们。
- **macOS 菜单**：应用菜单的"设置…"（⌘,）打开设置页（先关掉上面打开的页面和对话框）；新增"文件"菜单"关闭窗口"（⌘W），
  效果同窗口关闭按钮：窗口隐藏，FerryBeam 留在菜单栏。这三项的文字由 Dart 经 `configureTray` 传给原生（`DesktopIntegration.swift`
  的 `installAppMenuItems`）；"关于 / 隐藏 / 退出"等其余菜单项仍是 MainMenu.xib 里的英文，没有本地化。
  自启动说明在 macOS 上说"菜单栏"，Windows 上说"托盘"（`PlatformServices.isMacOS`）。
- 截图：`test/screenshots_ui_test.dart` 的 `p2p-` 用例（`FB_SHOTS=1 FB_SHOTS_DIR=docs/screenshots flutter test test/screenshots_ui_test.dart --plain-name p2p`，
  Windows 用微软雅黑、macOS 用冬青黑体），输出 `app/docs/screenshots/p2p-*-phone.png`（Android 样式 390 宽）和 `p2p-*-wide.png`（Windows 1280×800）。
- 交互约定：拖放（选好目标后）、分享菜单（确认后）、附件按钮选择的文件**立即发送**；粘贴（Mac 上 ⌘V，其他电脑 Ctrl+V）的文件先放进发送框，
  按发送才发（粘贴不如前几种明确）。时间线条目可删除，所以误发可撤回。

## 6. 依赖与选型理由

| 依赖 | 版本 | 用途 | 为什么选它 |
|---|---|---|---|
| `material_ui` | 1.11 | 组件库 | Flutter 3.50 起 Material 已拆到独立包，模板默认用它。本地化委托要用它自带的 `GlobalMaterialLocalizations.delegates`，不是 `flutter_localizations` 里的同名类 |
| `cupertino_ui` | 1.1 | iPhone 上的 iOS 警告框、开关、转圈 | 本来就是 `material_ui` 的依赖，改为直接依赖；只在 `ui/widgets/adaptive.dart` 里用，主题平台为 iOS 时才出现 |
| `flutter_rust_bridge` | 2.13.0（稳定版） | Rust 桥接 | 规格指定。2.14 还是 beta |
| `freezed_annotation` / `freezed` / `build_runner` | 3.1 / 4.0 / 2.17 | FRB 为"带数据的 Rust 枚举"生成 Dart sealed 类时需要 | 事件类型必然是带数据的枚举，所以现在就接入并验证 |
| `qr` | 4.0.1 | 生成二维码矩阵 | 纯 Dart、Dart 团队成员维护；自己用 `CustomPainter` 画（30 行），不引入带界面的二维码包 |
| `mobile_scanner` | 7.5.0（2026-11-01） | Android 扫码 | 维护活跃，`build.gradle.kts` 已显式处理 AGP 9 / 内置 Kotlin；默认内置 ML Kit 模型，离线可用 |
| `file_selector` | 1.1.0 | 选文件 / 选目录 | Flutter 官方维护，Windows 与 Android 都有实现 |
| `desktop_drop` | 0.8.4 | Windows 拖放 | 维护活跃。0.9.x 要求 `cross_file ^0.4`，与 `file_selector` 冲突，所以停在 0.8.4 |
| `pasteboard` | 0.6.0（2026-10-22） | Windows 读取剪贴板里的文件列表 | Flutter 自带 `Clipboard` 只有文字 |

**刻意没用插件、改为自己写原生代码的部分**（都很小，且第二阶段本来就要改它们）：

- Windows 托盘 / 窗口 / 单实例 / 自启：`tray_manager 0.9.0` 与 `window_manager 0.7.0` 在 2026-11-12 刚切到
  `nativeapi`（两周内发了 6 个版本，靠构建钩子编译 C++），风险高；`launch_at_startup` 停更且锁在旧版 `win32`。
  这几样用 Win32 API 各几十行，写在 runner 里（`desktop_integration.cpp`）。
- 通知：`flutter_local_notifications 23` 的 Windows 实现需要 ATL（`atlbase.h`），本机 Build Tools 的 C++ 工作负载
  不含 ATL，构建直接失败，而它是联合插件、无法只去掉 Windows 部分。改为：Windows 用托盘图标气泡
  （Win10/11 呈现为普通 toast），Android 在 `MainActivity.kt` 里直接发通知。
- Android 分享接收、前台服务、组播锁、通知权限：相关插件（`receive_sharing_intent`、`flutter_foreground_task` 等）
  对 AGP 9 的兼容情况不一，且前台服务第二阶段要直接承载 Rust 核心，必须自己掌握。

## 7. 与规格的偏离

1. 事件多了 `CircleChanged`（规格未列；核心库已提供）。
2. Android 上分享进来的文件先复制到 `cache/outbox/` 再发送（规格第 5 节是"只引用不复制"），原因是 `content://` 授权只在 Activity 存活期间有效。清理见第 11 节。
3. 规格要求"Android 用 Keystore 保护密钥"：做法是 Keystore 包裹一个 KEK，KEK 由 Kotlin 解出后交给 Rust 封装身份密钥（见第 3 节），
   不是由 Rust 回调 Kotlin。效果等价（离开这台设备的 Keystore 就解不开），且避免在 tokio 线程上调 JNI。
4. `handle_push` 的 `payload` 由 `RustBackend` 编成 JSON 字符串交给核心库（核心库目前返回 `unsupported`，界面也未调用）。

## 8. 交接清单

状态含义：**已验证** = 实际运行并看到结果（注明方式）；**已写未验证** = 代码已写且能编译 / 构建，但没有实际操作确认；
**未开始** = 没有代码。更新于第二阶段（接入核心库）。证据文件在 `app/docs/evidence/`，截图在 `app/docs/screenshots/`。

### A. 接入核心库

| 项 | 状态 | 说明 / 证据 |
|---|---|---|
| 桥接 crate 依赖 `ferrybeam-core`，FRB 暴露 `Node` 门面 | 已验证 | `rust/src/api/node.rs`；`cargo check` 无警告 |
| `RustBackend`（含事件流、"先订阅再重读"、错误码） | 已验证 | `test/rust_backend_e2e_test.dart` 7 个用例（两个真实节点：配对、补读待处理配对请求、双向文字、3 MB + 120 MB + 1 MB 双向文件逐字节比对、设置往返、删除同步、错误码）全过 |
| 数据映射单元测试 | 已验证 | `test/rust_mapping_test.dart` 20 个用例 |
| 应用默认用 `RustBackend`，`--backend=fake` 切回演示 | 已验证 | 组件测试仍用 FakeBackend |
| Windows：DPAPI 密钥保护 | 已验证 | `identity.key` 内容为 `FBK1` + DPAPI 头 `01000000d08c9ddf…`；重启后同一身份；`cargo test` 往返 |
| Windows：数据目录 | 已验证 | `%LOCALAPPDATA%\FerryBeam` |
| Android：Keystore 包裹的 KEK | 已验证 | `files/kek.bin`（60 字节）+ `identity.key` = `FBK1FBS1…`；冷启动多次身份不变 |
| 适配修复后的核心库（`done_path`、`UploadProgress` / `uploads()`、`respond_pairing_wait`、`QUIET_LOG_DIRECTIVES`、新错误码文案） | 已验证（Windows / 测试）| 端到端测试新增断言：发送方收到 `upload … done`、`uploads()` 为空、完成条目 `via=direct`；`e2e_windows.ps1` 日志里有 `upload done … via=direct`。映射测试 21 个、确定性测试文件 1 个。Android 上传时保持前台服务：**未验证**（手机锁屏） |
| `shutdown()` 后可立即删除数据目录 | 已验证 | 端到端测试 `tearDownAll` |

### B. 界面外壳

| 项 | 状态 | 说明 |
|---|---|---|
| 时间线 / 设备 / 设置三页 | 已验证 | Windows 实机截图 `windows-e2e-*.png`、Android `android-e2e-timeline-transfer.png` |
| 配对请求对话框 | 已验证（本次修了布局） | 之前在对话框里被拉伸成整屏高的白板（`PairingRequestCard` 的 `Column` 缺 `mainAxisSize.min`），截图 `windows-e2e-A-pairing-request.png` |
| 粘贴票据加入 | 部分验证 | 错误票据 → "这不是 FerryBeam 的票据" 已在真机上看到；正确票据的**粘贴**没走通，原因是 `adb shell input text` 经过手机上的中文输入法，`:` 被换成全角、重复字母被吞。真正加入用的是 `fb_args --join=` |
| 扫码配对 | 已写未验证 | 相机页从未在真机上打开 |
| 改名、移除、删除条目、改服务器地址 | 已写未验证（删除经核心库端到端测试） | 需手点 |
| 组件测试 | 已验证 | `test/app_test.dart` 9 个用例 |

已知的小问题（未修）：窄窗口桌面版输入提示略挤；文字链接不可点；添加设备对话框在对方加入后不会自动关闭（Windows 截图里可见）；
诊断页标题仍是"连接自检"。

### C. 平台集成 — Windows

| 项 | 状态 | 说明 / 证据 |
|---|---|---|
| 两个实例互相配对、互发文字、双向传文件 | 已验证（全自动） | `tool/e2e_windows.ps1` 多次 `RESULT: PASS`：3 MB / 120 MB / 2 MB 哈希一致，均为直连；日志 `evidence/windows-e2e-run.txt` |
| 接收方离线时发送、传输中被强杀、重启后续传 | 已验证 | 同上第二阶段：1 GB 文件在 B 收到约 330 MB 时强杀，重启后 4 秒续传完成（核心库修复前要 30 多秒才重连），SHA-256 一致；截图 `windows-e2e-B-resumed-1GB.png` |
| 仅局域网（两端 `Offline` 策略）下的全新配对与互传 | 已验证 | `e2e_windows.ps1 -Policy offline -SkipResume`：两端日志 `relay in use: none`，票据在切到 Offline 之后生成，配对 1.56 秒，3 MB / 120 MB / 2 MB 哈希一致；`evidence/windows-e2e-offline-run.txt` |
| 命令行端 ↔ 图形端 | 已验证 | `tool/e2e_cli_gui.ps1`：命令行端常驻、`accept` 图形端的加入请求，双向文字、25 MB / 30 MB 双向文件哈希一致，命令行端时间线里 `done_path=direct`；`evidence/cli-gui-e2e-run.txt` |
| 空闲连接的路径（Windows 双实例） | 已观察 | 8 分钟内无跳变、无中转询问，见第 4 节"路径观察" |
| 单实例 | 已验证 | 无参数第二次启动 → 进程立即以 0 退出，`ferrybeam` 进程数仍为 1 |
| `--data-dir` 绕过单实例 | 已验证 | 双实例脚本 |
| 开机自启开关 | 已验证（注册表） | `--autostart=on` 后 `HKCU\…\Run\FerryBeam = "…\ferrybeam.exe" --minimized`，`off` 后该值消失（测完已关）。**重启后是否以托盘方式启动未验证**；设置页上的开关本身没手点 |
| `--minimized` 启动不显示窗口 | 已验证 | `MainWindowHandle = 0` |
| 托盘图标存在 | 间接验证 | Win11 的 `HKCU\Control Panel\NotifyIconSettings` 里有本 exe、提示文字 `FerryBeam` 的条目；UI 自动化在任务栏里没枚举到托盘按钮（图标在折叠区）。左键 / 右键菜单 / 关闭到托盘需手点 |
| 拖放、粘贴、系统通知（托盘气泡） | 已写未验证 | 需手动 |
| 新核心库（内部存储，b4d3043 之上）的回归（2026-11-16） | 已验证 | 最终构建上各跑一次：`e2e_windows.ps1` PASS，120 MB 1.3 秒（91.9 MiB/s，直连；较早一次 3.1 秒 / 38.7 MiB/s），1 GB 在 314 MiB 处强杀、重启后 9 秒续传完成（较早一次 19 秒）；`-Policy offline -SkipResume` PASS（120 MB 1.5 秒）；`e2e_cli_gui.ps1` PASS。正式构建（release）的 `data/app.so` 里没有任何钩子字符串（含新加的 `save-received-to` 等）。收到的文件都落在 `<数据目录>\files\received\` |
| 收到的文件：预览、另存为、"来自网络"标记、程序文件提示、导出后删除询问、重新开始 | 已验证（全自动） | `tool/e2e_windows_files.ps1` 41 项全部 ok，见 11.5 |

### C. 平台集成 — Android（Pixel 8，Android 17）

| 项 | 状态 | 说明 / 证据 |
|---|---|---|
| 与 Windows 配对、双向文字 | 已验证 | Windows 显示二维码和票据（`windows-add-device-qr.png`），手机用 `fb_args --join=<票据>` 加入，1.8 秒；"你好，来自 Windows" / `hello_Windows_from_Pixel` 双向到达 |
| Windows → 手机 文件 | 已验证 | 120 MB（11.7 秒，约 10 MiB/s）、200 MB（约 20 秒）、300 MB（约 30 秒），均直连，SHA-256 一致。手机是 **debug 构建**（Rust 未优化），吞吐偏低 |
| 手机 → Windows 文件 | 已验证 | 110 MB 随机文件经分享 intent 发出（outbox 复制 < 1 秒），8.3 秒到达（约 13 MiB/s），直连，SHA-256 一致 |
| 连上中转、拿到中转地址 | 已验证 | `home is now relay https://aps1-1.relay.n0.iroh.link./`，启动后不到 1 秒；诊断页截图 `android-diagnostics-relay.png`（含 wlan0 地址 192.168.1.111）；**有网络时没有再出现** `failed to read system DNS configuration` |
| 前台服务 + 进度通知 | 已验证（dumpsys） | 300 MB 下载期间 `TransferService isForeground=true types=0x1`，通知 id=100、渠道 `transfers`、`ONGOING_EVENT`，标题 `big3-W.bin`、文字 `10.0 / 300 MB`、进度递增；下载完成后服务停止。`evidence/android-foreground-service-dumpsys.txt`、截图 `android-e2e-timeline-transfer.png` |
| 应用在后台时收到内容发通知 | 已验证（dumpsys） | 按 Home 后 Windows 发文字 + 文件 → `id=1 channel=arrivals`，标题 `Windows-PC`、内容"2 条新内容" |
| 后台时开始下载能否启动前台服务 | 未验证 | 预期被系统拒绝（第一阶段已观察到异常被捕获） |
| 通知权限弹窗 | 已验证 | `pm revoke` 后启动 → 系统弹窗"允许 FerryBeam 向您发送通知吗？"→ 点"允许"→ `granted=true` |
| 组播锁 | 已验证（拿到锁） | `multicast lock held=true`；手机与电脑之间 mDNS 发现本身没单独验证 |
| 网络变化通知核心库 | 部分验证 | 回调确实触发（`network changed (available)` / `(link properties)`，Kotlin 日志）；**切换网络后的效果未验证**（不能动手机的网络设置） |
| **安全：外部应用经 `fb_args` 操纵应用** | 已修复并验证 | 见第 4 节"启动参数"。手机（锁屏）上装默认 release APK：带 `--data-dir … --auto-accept --ticket-out=…` 启动后 logcat 只有 `ignoring launch options`、没有任何 `FB_TEST` 行、票据文件没有生成；默认 APK 的 `libapp.so` 不含钩子字符串。Windows 默认构建：带 `--data-dir --auto-accept --ticket-out --test-log --shot --backend=fake` 启动，目录 / 票据 / 日志 / 截图都没有生成，节点用的是默认数据目录；第二次带 `--data-dir` 启动时按单实例交给已运行的实例 |
| **安全：分享入口** | 已修复，部分验证 | Kotlin 只接受 `content://`，且拒绝本应用自己的提供者（按 authority 前缀和 `resolveContentProvider` 的包名判断）；文件全部被拒的分享整体丢弃。Dart 侧收到分享后先弹确认框（文字摘要、每个文件的名字和大小），点"发送"才发，点"取消"会删除 `cache/outbox` 里的副本。验证：手机上 `file:///data/user/0/app.ferrybeam/files/kek.bin` 和 `content://app.ferrybeam.androidx-startup/x` 两个分享都被拒（logcat `refused 1 shared item(s)`）；确认框有组件测试（取消不发、确认后发）。真机上确认框的外观、来自相册的 `content://` 分享能否通过：**未验证**（手机锁屏） |
| 分享菜单：文字（冷 / 热启动） | 已验证（debug 与 release） | `am start -a SEND -t text/plain …`；修了一个冷启动缺陷：分享先于节点启动到达时报 `node not started` 且内容丢失（`AppShell._onShare` 现在先 `await controller.whenReady`） |
| 分享菜单：单个文件（冷 / 热启动） | 需要重测 | 上一轮是用 `file://` 测的，这条路径现在按设计被拒绝；`content://` 分享只能从相册 / 文件应用手动测（shell 无法替 MediaStore / ExternalStorageProvider 的 URI 授权） |
| 分享菜单：多个文件 | 未验证 | `am start` 无法构造 `Uri` 列表的 `EXTRA_STREAM`；需手动从相册 / 文件应用分享 |
| release 构建下外部 intent 是否被接收 | 已验证 | release APK：外部 `ACTION_SEND`（冷 / 热）与 `fb_args` 都生效；Flutter 的 "will be IGNORED in release builds" 告警只针对它自己的入口处理，不影响我们在 Kotlin 里读 Intent |
| 返回键 | 已验证 | 诊断页按返回回到三页外壳，前任记录的"离开前台"没有复现 |
| 扫码 | 已写未验证 | 需人拿手机 |
| FCM 唤醒 | 未开始（按计划） | |

真机测试时手机已解锁、连在 192.168.1.111；电脑 192.168.1.103，同一网段。电脑上 `ferrybeam.exe`（debug 路径）已有入站放行规则，本次没有出现防火墙提示。

### Android 补测（2026-11-16 真机，`tool/android_followup.ps1` 全部阶段 PASS）

手机 Pixel 8（192.168.1.111）与电脑（192.168.1.103）同一 Wi-Fi；用的是 60a7c33 之后构建的产物（带钩子 / 默认 release APK、
带钩子的 Windows 包、命令行端 22:45 版）。手机屏幕由主管的后台循环保持唤醒（每 45 秒发唤醒键），所以**手机休眠 / Wi-Fi 省电下的行为不在本次范围内**。
证据：`app/docs/evidence/android-followup/`（`summary.txt` 是脚本原始结论，`flap-analysis.txt` 是路径观察的整理，其余为筛过并打码的日志）。

| 项 | 结果 | 关键数据 |
|---|---|---|
| 默认 APK 的安全检查（`security`） | PASS | 默认 APK 无钩子字符串；`fb_args` 被忽略；`file://` 与本应用提供者的分享 2/2 被拒 |
| 配对、双向文字（`pair`） | PASS | 用 `fb_args --join=` 加入，4 秒内双向文字到达 |
| release 速度 Windows → 手机 | PASS | 120 MiB 直连，核心库计 3.7 秒（32 MiB/s），从条目出现到完成约 5.5 秒；哈希一致 |
| release 速度 手机 → Windows | PASS | 110 MiB 直连 3.0 秒（37 MiB/s）；续传那次 300 MiB 剩余部分 59.5 MiB/s；哈希一致 |
| 空闲路径观察（`flap`） | PASS，**未复现跳变** | 空闲 330 秒后每 60 秒发 40 MiB，共 3 次：两端只报告过 `direct`，发送方每次 `upload … via=direct`，手机上 0 次"是否走中转"询问；iroh 路径事件在空闲期间 0 次变化 |
| 手机只在上传时前台服务保持 | PASS（人工采样） | 手机发 300 MiB 期间 `isForeground=true`，上传结束后 4 秒内服务停止（`foreground-service-upload.txt`）。脚本的自动检查原来可能被前面下载留下的服务误判，已改为在条目出现后才检查 |
| 手机发大文件的准备耗时 | 已测 | 110 MiB 98 ms，300 MiB 294 ms（文件刚生成，在页缓存里；冷文件未测）。准备太快，没观察到准备期间的前台服务 |
| 续传 Windows → 手机，中途 `am force-stop` | PASS | 300 MiB 收到 114 MB 时强杀，重启后约 1 秒重新直连，7 秒完成；哈希一致 |
| 续传 手机 → Windows，中途强杀 Windows | PASS | 300 MiB 收到 102 MB 时强杀，重启 6 秒后完成；哈希一致 |
| 两端 `Offline` 策略全新配对与互传 | PASS | 两端 `relay in use: none`；双向文字、30 MiB 双向文件哈希一致 |
| 命令行端 ↔ 手机 | PASS | 命令行端常驻 `accept` 手机的加入请求；双向文字、25 MiB 双向文件哈希一致 |
| 无网络时 mDNS 告警是否已被压掉 | 未验证 | 需要手机断网，不能由我们改网络设置 |
| 分享菜单的 `content://` 路径、多文件分享、确认框外观、扫码 | 未验证 | 需要人手操作（手工检查清单） |

**成员模型重做后的回归（2026-11-16 03:02，核心 497114d，界面已改为自动 / 高级设置）**：pair、flap（空闲 330 秒 + 3 轮 40 MiB，无跳变、0 次询问）、
release 速度（Windows → 手机 120 MiB 15.5 MiB/s；手机 → Windows 110 MiB 36 MiB/s）、上传时前台服务、双向强杀续传（重启后 15 秒 / 6 秒完成）、
仅局域网全新配对与互传全部 PASS，哈希一致。`security` 第一次 FAIL 是脚本问题（启动日志被手机的日志环形缓冲冲掉，已改为从头流式记录），
`cli` 第一次手机加入命令行端超时（`pairing_unreachable`，20 秒），**两项重跑都 PASS**；命令行端那次超时的原因没有查清，属偶发。
收尾时重装默认 APK 被 **Google Play 保护机制的弹窗**拦住（"要发送应用以进行安全检查吗？"），需要用户本人选择，我们没有点；
因此手机上目前装的是**带测试钩子**的 release 包（数据已清空、测试文件已删）。用户处理弹窗后执行
`adb install -r app\build\hooks\app-release-default.apk`，再 `pm clear app.ferrybeam` 并重新授予通知权限。原始结论：
`app/docs/evidence/android-followup/summary-run-0302.txt`（第一次完整运行）与 `summary.txt`（重跑）。

另外观察到：手机上 iroh 报了 4 次 `The relay is rate-limiting this endpoint`（n0 公共中转对本端限速），都在大文件传完之后，不影响直连传输。

### Android 测试包 `app.ferrybeam.dev`（2026-11-16，分支 `android-verify`）

与 macOS / iOS 的 dev 风味同一思路：**带测试钩子的构建一律是独立应用 `app.ferrybeam.dev`**，显示名"FerryBeam Dev"，
琥珀色图标底色、图形下多一道横线（主题图标下也能区分）。与正式包可以同时安装，数据目录、Keystore（另用别名
`ferrybeam_dev_kek_wrap`）、通知渠道、提供者 authority（`${applicationId}.files`、`.androidx-startup`、`.mlkitinitprovider`）、
`DYNAMIC_RECEIVER_NOT_EXPORTED_PERMISSION` 全部随应用 ID 变，没有任何共享；保存到相册的子文件夹是 `FerryBeam-dev`。

| 位置 | 做法 |
|---|---|
| `android/app/build.gradle.kts` | `applicationId = if (fbTestHooks) "app.ferrybeam.dev" else "app.ferrybeam"`；`namespace` 和 Kotlin 包名不变。带钩子时把 `src/hooks/res`（名字、图标）加到构建类型的资源目录。**构建期防线**：`androidComponents.onVariants` 里"应用 ID 是 dev ⇔ 带钩子"不成立就 `GradleException` |
| `FerryBeamApp.kt` | **运行期防线**：进程一启动就比较 `BuildConfig.FB_TEST_HOOKS` 与实际安装的 `packageName`，不一致就记一条日志并 `exitProcess(78)` |
| `lib/main.dart` | 再一道：带钩子且在 Android 上时问 Kotlin 当前包名（通道方法 `packageName`），不是 `app.ferrybeam.dev` 就 `exit(78)`（不带钩子的构建里这段被编译掉） |
| `MainActivity.kt` 分享入口 | 本来就按当前 `packageName` 判断"本应用的提供者"，dev 包拒绝 `app.ferrybeam.dev.*`，不用改 |
| `tool/build_test_hooks.ps1`、`build_test_hooks.sh` | 构建后用 `aapt2` 核对包名（不带钩子必须是 `app.ferrybeam`，带钩子必须是 `app.ferrybeam.dev`） |
| `tool/android_followup.ps1`、`e2e_mac_android.py`、`e2e_ios.py`（Pixel 一侧） | 只操作 `app.ferrybeam.dev`；正式 APK 只做静态检查、不安装 |

验证（Windows 开发机，Pixel 8）：
- 两个包同时在手机上：`pm list packages ferrybeam` → `app.ferrybeam`、`app.ferrybeam.dev`。
- `aapt2 dump`：正式包 `app.ferrybeam` / "FerryBeam" / `app.ferrybeam.files`；dev 包 `app.ferrybeam.dev` / "FerryBeam Dev" / `app.ferrybeam.dev.files`、
  `app.ferrybeam.dev.androidx-startup`、`app.ferrybeam.dev.mlkitinitprovider`。dex 里：正式包只有 `ferrybeam_kek_wrap`、有 `ignoring launch options`；
  dev 包只有 `ferrybeam_dev_kek_wrap`、`FerryBeam-dev`，没有 `ignoring launch options`。
- 构建期防线：临时把应用 ID 写死后，"带钩子 + `app.ferrybeam`"和"不带钩子 + `app.ferrybeam.dev`"两种构建都在 Gradle 配置阶段失败，报错写明原因（改动已还原）。
- 运行期防线：临时关掉 Gradle 检查，做了一个"不带钩子 + `app.ferrybeam.dev`"的包装到手机上启动：logcat
  `refusing to start: package app.ferrybeam.dev with test hooks false`、`System.exit called, status: 78`，进程没有被系统重新拉起；随后装回正常的 dev 包。
  另一个方向（带钩子 + `app.ferrybeam`）不能在手机上试（会覆盖机主的包），Dart 侧那道检查也因此只做了代码审读，**未在真机触发**。

### Android 发送文件副本的清理（2026-11-16，与 iOS 同一套规则）

分享进来的文件由 `MainActivity.kt` 复制到 `cache/outbox/<n>/<名字>`；"+"选的文件由 file_selector 复制到 `cache/<uuid>/<名字>`，
现在 `pickFiles`（`lib/platform/real_platform_services.dart`）再把它**移**进 `cache/outbox/p<微秒>/<名字>`（同一分区，是改名），
删掉 file_selector 留下的空文件夹；移失败就原地发送。Kotlin 的 `nodeEnvironment` 返回 `outboxDir = cache/outbox`，
于是 `AppController` 在 Android 上也有 `Outbox`（`lib/state/outbox.dart`，iOS 的那一套，没有另写）：
发送时核心库 `send_files_moving` 把文件移进 `files/sent/`，outbox 里只剩空文件夹；每次启动清掉一小时内没改动的文件夹
（空文件夹、发送失败留下的副本；一小时的间隔保护正在准备发送的副本）；"重新开始"清空 outbox。
单元测试 `test/outbox_test.dart` 加了 Android 路径的用例；**真机上"+"选文件后移进 outbox、启动清理的效果未验证**（选文件要人点屏幕，release 包不能 `run-as` 看缓存目录）。

### 对外入口逐项检查（安全审查后）

| 入口 | 结论 |
|---|---|
| `MainActivity`（`exported="true"`：启动器、`SEND` / `SEND_MULTIPLE`） | 启动参数见上（默认构建不读）；分享只接受其他应用提供者的 `content://`，且要用户确认。没有 deep link / `VIEW` intent-filter |
| `TransferService` | `exported="false"`，只有本应用能启动；它读的 extra 只是通知标题 / 文字 / 进度 |
| 通知点击的 `PendingIntent` | 显式指向 `MainActivity`、`FLAG_IMMUTABLE`、不带 extra |
| 插件带进来的组件（合并后的清单） | ML Kit / CameraX 的服务和 `MlKitInitProvider`、`androidx.startup` 提供者、`GoogleApiActivity` 都是 `exported="false"`；唯一导出的是 `androidx.profileinstaller.ProfileInstallReceiver`，要求 `android.permission.DUMP`（只有系统 / shell 有） |
| `<queries>` 里的 `PROCESS_TEXT` | 只是声明可查询，不是入口 |
| Windows 命令行 | 默认构建只认 `--minimized`；自启注册表项写的也只有它 |

### 第三阶段接手建议

1. outbox 清理、Android 冷启动分享的多文件 / `content://` 实测、粘贴路径用真实剪贴板实测（手工清单见交付报告）。
2. 前台服务在后台启动被拒时的处理（第二阶段 FCM 方案见 `app-toolchain.md` 第 6 节）。
3. 界面层对 `BackendException` 的统一本地化（目前只有加入页按错误码本地化，其余直接显示英文 `message`）。

## 9. macOS 版（2026-11-16，分支 `macos`）

结论：能构建、能运行，两个 Mac 实例之间配对、双向文字、双向文件（含 120 MB）都已实测通过，哈希一致。
和 Android 手机的互传**还没测**（由另一位工程师用真机脚本验收）。下表"已验证"都是在本机实际运行看到的结果。

### 9.1 文件

```
macos/
  Podfile                       post_install 给 ferrybeam_bridge 补系统库链接参数（见 app-toolchain.md 第 8 节）
  Runner.xcodeproj              手动签名（Apple Development，团队 365SB2575S）、Hardened Runtime；Release / Profile 不注入 get-task-allow
  Runner/
    AppDelegate.swift           关窗不退出、点 Dock 图标重新显示窗口、启动网络监听
    MainFlutterWindow.swift     把命令行交给 Dart；启动时就运行 Dart 引擎（窗口隐藏时也要启动节点）；--minimized / 登录项启动时不显示窗口
    DesktopIntegration.swift    app.ferrybeam/desktop 通道：单实例、菜单栏图标、通知、登录项、nodeEnvironment（目录、设备名、KEK）
    KeyVault.swift              钥匙串里的密钥加密密钥（KEK）
    NetworkWatcher.swift        NWPathMonitor → 桥接库的 ferrybeam_network_changed
    Info.plist                  显示名、本地网络用途说明、Bonjour 服务类型；en / zh-Hans 的 InfoPlist.strings
    Release.entitlements        空：不开沙盒、Hardened Runtime 无任何例外
    DebugProfile.entitlements   只有 allow-jit（debug 是 JIT）
rust/src/apple.rs               C 入口 ferrybeam_network_changed（对应 Android 的 JNI 入口）
rust/src/keys.rs                macOS 用与 Android 相同的 sealed 封装；拿不到 KEK 时返回 keychain_unavailable，不退回明文
tool/build_test_hooks_macos.sh  构建带钩子 / 不带钩子的两个 release 包并检查钩子字符串和签名
tool/make_icons_macos.swift     按 macOS 图标网格画应用图标（与 Windows / Android 同一图形）
```

### 9.2 已定的取舍

- **不开 App Sandbox，开 Hardened Runtime**。核心库按路径读写文件，发出的文件之后还要按原路径续传、给其他设备提供；
  沙盒下应用重启后会失去这些路径的访问权。**已知限制**：上架 Mac App Store 必须开沙盒，那时要另行处理文件访问
  （安全范围书签，或发送前复制进应用容器），现在的分发方向是开发者证书签名、以后用 Developer ID 公证。
- **Hardened Runtime 没有任何例外**：没有 `allow-dyld-environment-variables`、`disable-library-validation`、
  `allow-unsigned-executable-memory`；release 也没有 `allow-jit`。Xcode 用开发证书签名时会自动加
  `com.apple.security.get-task-allow`（允许同一用户的其他进程挂调试器读内存，公证也会拒绝），
  Release / Profile 设了 `CODE_SIGN_INJECT_BASE_ENTITLEMENTS = NO` 去掉它；Debug 保留（要调试）。
- **桥接库只从应用包里加载**：`lib/main.dart` 的 `_bridgeLibrary()` 在 macOS 上用绝对路径
  `FerryBeam.app/Contents/Frameworks/ferrybeam_bridge.framework/ferrybeam_bridge`（由 `Platform.resolvedExecutable` 推出）。
  flutter_rust_bridge 默认的加载器在 macOS 上同样会先找"当前目录/rust/target/release/"和环境变量
  `FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR` 指的目录。Rust 静态链接进这个框架，运行程序直接链接它（`otool -L` 可见）。
- **私钥保护**：与 Android 同一方案——随机 32 字节 KEK，Rust 用 ChaCha20-Poly1305 封装身份私钥
  （`identity.key` = `FBK1` + `FBS1` + nonce + 密文，68 字节）。KEK 放在**登录钥匙串**，而不是原计划的
  "数据保护钥匙串"（iOS 式、带访问组、`…ThisDeviceOnly`）：macOS 上程序只有在访问组得到**描述文件**授权时才能用后者，
  只用开发证书签名、没有描述文件时钥匙串直接回 `-34018 errSecMissingEntitlement`（实测；加 app group 也不行）。
  `KeyVault.swift` 只有在下面几条全部成立时才用这一项（安全审查后加强，2026-11-16）：
  - **只认登录钥匙串**：按用户数据库里的主目录（`getpwuid`，不看 `$HOME`）打开 `~/Library/Keychains/login.keychain-db`，
    查找用 `kSecMatchSearchList` 只给这一个钥匙串，新建用 `kSecUseKeychain` 指定它；不依赖默认钥匙串和搜索列表
    （同一用户的程序都能改）。读到后再用 `SecKeychainItemCopyKeychain` 核对项所在的文件就是它。
  - **只信任 FerryBeam 自己**：每个能解密的访问项都只列一个程序，且它的代码要求与本进程的指定要求
    （`SecCodeCopyDesignatedRequirement`）逐字节相同。读要求用的 `SecTrustedApplicationCopyRequirement` 在
    Security.framework 里导出、但不在公开头文件里，经 `dlsym` 调用；将来系统里没有这个函数时一律拒绝（宁可启动失败）。
    只按"能满足"判断不够：信任"本团队任何程序"的项 FerryBeam 也能读，实测会被这条拒绝。
  - **分区必须正好是本团队**：分区列表（访问项 `partition_id` 的说明，十六进制编码的属性列表 `Partitions`）
    必须存在且只含 `teamid:<团队 ID>`，团队 ID 从本进程签名里取。旧格式钥匙串（版本 256）里的项没有分区，一律拒绝。
  - **不弹任何框**：文件钥匙串不理会 `kSecUseAuthenticationUIFail`（审查者实测会弹授权框并阻塞），所以每次读写前
    `SecKeychainSetUserInteractionAllowed(false)`、用完恢复原值（进程级设置，在锁内）。`-25293`、`-25308`
    等一切非"不存在"的错误都按"钥匙串不可用"处理，**绝不**当成"不存在"去新建。
  - 不同步到 iCloud 钥匙串；钥匙串服务名由 Bundle ID 得出（`app.ferrybeam.identity-kek`；带钩子的构建是
    `app.ferrybeam.dev.identity-kek`，见下）。
  - 拿不到 KEK：节点不启动，错误码 `keychain_unavailable`；KEK 打不开已有的身份私钥：错误码 `identity_key_mismatch`
    （桥接层在 macOS / iOS 上把核心库的 `key_protector` 改报为它，仅限"用这个 KEK 解封失败"，其他格式问题仍是 `key_protector`）。
    两种情况启动页都显示中英文说明。`keychain_unavailable` **不**给清除按钮（钥匙串本身不可用，清了也没用）；
    `identity_key_mismatch`（常见原因：用户重置了登录钥匙串）给"清除本机数据，作为新设备重新开始"，二次确认的文字说明
    这台 Mac 上的记录会清空、需要重新和其他设备配对、建议先在其他设备上移除这台 Mac。因为 KEK 只可能来自 FerryBeam
    自己建的钥匙串项，清除重来不会让别人的密钥被用上。
    **比 Android 严**（Android 拿不到 KEK 时退回明文文件）。
  - 被别的程序在登录钥匙串里抢先放了同名项（分区不是本团队），FerryBeam 会拒绝并且无法启动，直到那一项被删掉——
    这是拒绝服务，不会泄露密钥；同一用户的恶意程序本来也能删数据目录。
  - **逐字节比较指定要求的含义**：FerryBeam 的指定要求是
    `identifier "app.ferrybeam" and anchor apple generic and certificate leaf[subject.CN] = "<证书名>" and certificate 1[…] /* exists */`。
    只要签名人或证书类型变了（例如从 Apple Development 换成 Developer ID Application，证书名不同），新版本的指定要求就和
    钥匙串项访问列表里记录的不一样，读取会被拒绝（`keychain_unavailable`，不弹框），应用起不来。
    同一张证书正常续期、名称（CN）和团队（OU）都不变时指定要求不变，不受影响——这一点是**推断**，没有经历过续期来验证。
  - **换证书时怎么办**：
    - **首选：第一个公开发布的版本就用 Developer ID 证书签名，不做迁移。** 现在只有开发机上有用开发证书建的项；
      切换时在开发机上手工删掉旧项（钥匙串访问里删 `app.ferrybeam.identity-kek`，同时删数据目录，重新配对）。
    - 如果将来真有已发布的用户要迁移：发一个仍用**旧证书**签名的过渡版，它照常读出 KEK 后**另建一项**
      （例如账户名 `v2`），这一项的访问列表**只**信任 Developer ID 版本的指定要求（`SecTrustedApplicationCreateFromRequirement`
      或等价做法），新版本只读 `v2`。不能让同一项同时信任新旧两个程序：现在的检查要求"恰好一个受信程序且就是自己"，
      两个受信程序会被拒绝，新旧版本都会起不来。过渡版写入的新项分区是旧版本自己的团队；团队不变时满足检查，
      团队也变了则需要另想办法（例如改用数据保护钥匙串）。
  - **长期方案**：有 Developer ID 描述文件后改用数据保护钥匙串（访问组隔离、`…ThisDeviceOnly`），并按上一条迁移。现在不做。
  - **进程级开关**：`SecKeychainSetUserInteractionAllowed` 作用于整个进程。以后加入别的钥匙串使用者（插件、登录功能）时，
    它们在 FerryBeam 启动取 KEK 的那一刻可能失败而不是弹框，需要与 `KeyVault` 的锁协调或保证不需要界面。
- **单实例**（与 Windows 一致）：第二个 FerryBeam 进程把第一个的窗口叫出来然后退出；只有带钩子的构建里、
  带 `--data-dir`（或 `FERRYBEAM_DATA_DIR`）的实例可以和别的实例同时运行。判断在 Dart 里做
  （`kTestHooks && options.dataDir != null`，正式构建里是常量 false），在启动节点之前经 `claimInstance` 告诉 Swift；
  核心库的数据目录锁仍阻止两个进程共用一个目录。"已有的实例"必须通过签名检查：按 PID 取对方代码
  （`SecCodeCopyGuestWithAttributes`），用本进程的指定要求 `SecCodeCheckValidity`；只是 Bundle ID 相同的冒牌程序
  不算，FerryBeam 照常启动（选签名检查而不是只靠数据目录锁：保留"把已运行的窗口叫出来"的体验，锁仍兜底）。
  有别的实例在运行时，新进程的窗口先不显示，等 Dart 认领成功才显示，所以交接时不会闪一下。
- **"显示窗口"的分布式通知**名为 `<Bundle ID>.show-window`，正式版和 `dev` 版互不唤起。
- **目录名**：`Info.plist` 的 `FBDirectoryName` 缺失或不是单纯的名字（空、以 `.` 开头、含 `/` 或 `..`）时，正式版回落为
  `FerryBeam`，其他 Bundle ID 回落为 `FerryBeam-<Bundle ID>`，不会落到正式版的目录。
- **带钩子的构建是单独的 `dev` 风味**：Xcode 方案 `dev`、配置 `Debug-dev / Release-dev / Profile-dev`，
  Bundle ID `app.ferrybeam.dev`、显示名 "FerryBeam Dev"、数据目录的文件夹名 `FerryBeam-dev`，
  钥匙串服务名随 Bundle ID 变。所以带钩子的包读不到正式版的 KEK（访问列表只信任 `app.ferrybeam` 的指定要求），
  也不会和正式版互相"交接"。Dart 侧：macOS 上带钩子却不是 `dev` 风味（`appFlavor`）的构建一启动就退出（退出码 78）。
- **收到的文件的隔离属性**：核心库给收到的文件和为它们新建的文件夹打 `com.apple.quarantine`（`0081`，见 `docs/core-api.md` 11.5a）。
  应用的 `Info.plist` **不开** `LSFileQuarantineEnabled`（开了会让应用自己写的所有文件都带隔离属性，包括数据库）。
- **关窗不退出**（对应 Windows 的关到托盘）：窗口关掉后继续收文件；点 Dock 图标或菜单栏图标的"显示"回来；
  菜单栏图标"退出"、应用菜单或 ⌘Q 真正退出。菜单栏图标是应用图标的图形（模板图，随明暗模式着色），菜单文字由 Dart 本地化（`configureTray`）。
- **登录项**（开机自启）：设置页的开关调用 `SMAppService.mainApp`（macOS 13+；12 上开关无效、读回 false）。
  **默认关闭，与 Windows 一致**：只有用户在设置里打开才注册，应用自己从不注册。登录项启动时窗口不显示（判断 Apple 事件的 `keyAELaunchedAsLogInItem`）。
- **通知**：`UNUserNotificationCenter`。不在首次启动时要权限（首次启动不让用户做选择），第一次真有通知要发时才请求；
  点通知把窗口叫出来。和其他平台一样，只在窗口不在前台时发。
- **网络变化**：`NWPathMonitor` 发现网络状态或接口集合变化（启动时那一次不算），等 0.5 秒合并抖动后，
  用 `dlsym` 调桥接库导出的 `ferrybeam_network_changed`，通知所有活着的节点（和 Android 的 JNI 入口同一做法，
  不经过 Dart，界面在不在都行）。iroh 在 macOS 上本身也监听路由变化，这一层是补充。
- **数据目录**：`~/Library/Application Support/FerryBeam`（核心库建为 0700，`identity.key` 0600），收到的文件在其中的 `files/`；
  设备名取系统的"电脑名称"（`Host.current().localizedName`）。
- **本地网络权限与局域网发现**：`Info.plist` 有 `NSLocalNetworkUsageDescription`（英文 / 简体中文：
  "FerryBeam 会在同一个网络里把内容直接传给你的其他设备，更快，也不经过外网。"）和 `NSBonjourServices = _ferrybeam._udp`。
  核心库的 mDNS 用 `iroh-mdns-address-lookup 0.6.1`（底层 `swarm-discovery 0.6.6`），服务名 `ferrybeam`，
  记录是 `<设备 ID>._ferrybeam._udp.local`；0.6.6 起发标准 DNS-SD 的 PTR / SRV / TXT（TTL 120 秒），
  源码注释写明是为了让 macOS / iOS 的 `NWBrowser` 和 Android 的 `NsdManager` 能看到——**是否真能被 Bonjour 浏览到没有实测**。
  它自己开 UDP 5353 组播套接字收发，不经过系统的 Bonjour 接口：macOS 上这受"本地网络"权限管；
  iOS 上自己收发组播还需要苹果特批的 `com.apple.developer.networking.multicast`（见 `docs/ios.md` 第 1 条）。

### 9.3 构建与运行

```bash
source scripts/env-macos.sh; cd app
flutter build macos --release                 # build/macos/Build/Products/Release/FerryBeam.app（arm64 + x86_64）
tool/build_test_hooks_macos.sh                # build/hooks/macos/FerryBeam.app（带钩子，dev 风味）+ build/hooks/macos-default/FerryBeam.app（不带）
flutter build macos --release --flavor dev --dart-define=FB_TEST_HOOKS=true   # 脚本里构建带钩子包的那一步，产物在 Release-dev/
swift tool/make_icons_macos.swift             # 重新生成应用图标
```

第一次全新构建约 15–20 分钟（Rust 要编 arm64 和 x86_64 两份；cargokit 会自动 `rustup target add x86_64-apple-darwin`），之后增量约 1 分钟。

两个带钩子的实例（参数与 `tool/e2e_windows.ps1` 第一阶段相同），两种启动方式都实测可用，命令行参数都能到 Dart 的 `main(args)`：

```bash
EXE=build/hooks/macos/FerryBeam.app/Contents/MacOS/FerryBeam   # 直接运行：stdout 有 Flutter 日志
W=$TMPDIR/fb-e2e-macos; mkdir -p $W
$EXE --data-dir=$W/A --device-name=Mac-A --auto-accept --ticket-out=$W/ticket.txt --test-log=$W/A.log \
     --shot-dir=$W/shots/A "--send-text=hello from A" --send-file=$W/small-A.bin --send-file=$W/big-A.bin \
     --locale=zh --theme=light --auto-download &
# 等 ticket.txt 出现（约 2 秒）
$EXE --data-dir=$W/B --device-name=Mac-B --join=@$W/ticket.txt --test-log=$W/B.log \
     --shot-dir=$W/shots/B "--send-text=hello from B" --send-file=$W/from-B.bin \
     --locale=zh --theme=light --auto-download &
# 完成标志：A.log 有 "download done from-B.bin"，B.log 有 "download done big-A.bin" 和 "download done small-A.bin"

# 或者经 LaunchServices（-n 每次开新实例）：
open -n build/hooks/macos/FerryBeam.app --args --data-dir=$W/A ...
```

结束用 `pkill -x FerryBeam`（或给各自的 PID 发 SIGTERM）。`--window=WxH` 在 macOS 上不认。

### 9.4 验证记录（本机：macOS 15.6，Apple Silicon，Xcode 26.3）

| 项 | 状态 | 证据 / 说明 |
|---|---|---|
| `flutter analyze` / `flutter test` | 已验证 | 无问题；54 通过、1 跳过（`rust_backend_e2e_test.dart` 标了 `@TestOn('windows')`，macOS 上要跑需改测试文件并传 KEK） |
| 桥接层 `cargo test --lib` / `cargo clippy --all-targets` | 已验证 | 2 个 macOS 测试通过（KEK 封装往返与错 KEK、无 KEK 拒绝启动）；clippy 0 警告 |
| 签名 | 已验证 | `codesign --verify --deep --strict` 通过；`TeamIdentifier=365SB2575S`，`flags=0x10000(runtime)`；release 的 entitlements 为空字典 |
| 两个 Mac 实例：配对、双向文字、3 MB / 120 MB / 2 MB 双向文件 | 已验证 | 配对 1.6 秒；全部 `via=direct`；120 MB 1.45 秒（82.9 MiB/s）；三个文件 SHA-256 一致 |
| 同上，两端 `--policy=offline`（仅局域网），经 `open -n --args` 启动 | 已验证 | `relay in use: none`；120 MB 58 MiB/s；哈希一致。iroh 路径日志显示两实例走本机网卡地址（不是 127.0.0.1），没有被拒的发送 |
| 本地网络权限 | 部分验证 | 两实例之间没有出现失败；系统是否弹过"本地网络"框不知道（屏幕截不到，也不能读隐私设置）。和手机之间的局域网直连要看这个权限，需真机验证 |
| 身份私钥加密 | 已验证 | 默认数据目录和测试目录里 `identity.key` 都是 68 字节 `FBK1FBS1…`；重启后同一身份（文件哈希不变），无弹框 |
| 钥匙串 | 已验证 | 登录钥匙串只多了一项 `app.ferrybeam.identity-kek`（今天新建的另外两项属于 AirWatch）；解密访问只信任 FerryBeam 的签名要求，分区 `teamid:365SB2575S` |
| 拿不到 KEK 时拒绝启动 | 已验证 | 改用登录钥匙串之前的版本拿到 `-34018`：日志 `keychain read failed: -34018`，节点报 `keychain_unavailable` 未启动，没有生成任何身份文件 |
| 正式构建里没有测试钩子 | 已验证 | `App.framework/Versions/A/App` 里 7 个钩子字符串一个都没有（带钩子的包里全有）；正式构建带 `--data-dir --auto-accept --ticket-out --test-log` 启动：目录、票据、日志都没生成，并按单实例交给已运行的实例后退出 |
| 只从包内加载桥接库 | 已验证 | 当前目录 `rust/target/release/` 和 `FRB_DART_LOAD_EXTERNAL_LIBRARY_NATIVE_LIB_DIR` 里放坏的 `libferrybeam_bridge.dylib`，同时设 `DYLD_INSERT_LIBRARIES` / `DYLD_LIBRARY_PATH` / `DYLD_FRAMEWORK_PATH`：应用照常启动，注入库没有运行（对照：同一个注入库在未加固的小程序里会运行） |
| 单实例 | 已验证 | 第二个正式构建进程 0 秒内退出，第一个仍在 |
| `--minimized` | 已验证 | 节点启动（`ready`），屏幕上 0 个窗口 |
| 从 Dart 退出（`quit`） | 已验证 | `--quit-after-shot` 3 秒内正常退出 |
| 通知 | 部分验证 | 第一次后台通知时系统确实发起了权限请求（`usernoted` 日志）；通知本身的外观、点通知回到窗口：未验证 |
| 菜单栏图标、关窗后留在后台、Dock 重新打开、登录项开关、拖放、粘贴、选文件、"在访达中显示" | 已写未验证 | 需人手操作（我不能点屏幕） |
| 网络变化通知核心库 | 已写未验证 | 符号 `_ferrybeam_network_changed` 已导出；切换网络不在可操作范围 |
| 与 Android 手机互传 | 未验证 | 交给真机端到端脚本 |

**手工检查清单**（给用户）：菜单栏图标在不在、菜单"显示 / 退出"；关窗后发文字仍能收到并有通知；点 Dock 图标回到窗口；
设置里打开"开机启动"后系统设置 → 通用 → 登录项里出现 FerryBeam、重启后不弹窗口；从访达拖文件到窗口、⌘V 粘贴文件、"+"选文件；
文件条目的"在文件夹中显示"；第一次弹出的"本地网络"框和通知权限框的文字。

### 9.5 安全审查后的修复与复验（2026-11-16）

独立审查提出的几项和我自己写的验证（不复用审查者的程序）。钥匙串的各种情况在**我自建的临时钥匙串文件**里测
（`security create-keychain` 建的都是旧格式 v256），用的是编进测试程序的 `KeyVault.swift` 原文件
（经 `keyEncryptionKey(keychainPath:service:)` 指向临时钥匙串，应用本身永远不传参数），测试程序用同一张证书签名；
没有碰用户的钥匙串搜索列表和正式版的 `app.ferrybeam.identity-kek`。

| 情况 | 结果 |
|---|---|
| 临时钥匙串里没有这一项 → 新建 | 拒绝（`no partition list`）：旧格式钥匙串里自己新建的项也没有分区；再启动一次仍拒绝、不会重建（项仍只有 1 个） |
| 预先放入、只信任本程序、无分区（审查者的攻击） | 拒绝：`no partition list` |
| 预先放入、对所有程序开放（`-A`） | 拒绝：`open to every program` |
| 预先放入、信任本程序和另一个程序 | 拒绝：`trusted by 2 programs` |
| 预先放入、只信任"本团队任何程序"这一代码要求（本程序满足它） | 拒绝：`trusted program is not FerryBeam`（只有逐字节比较指定要求才能挡住） |
| 预先放入、只信任别的程序（正常情况下会弹框问用户） | 0.01 秒内返回 `-25293`，不弹框；没有新建 |
| 钥匙串锁着（空的 / 已有这一项） | 都在 0.02 秒内失败（`-25293`），不弹框、不新建 |
| 以上每次调用前后进程的"允许交互"设置 | 调用后恢复原值（`yes`） |
| 登录钥匙串里的正常路径（`dev` 风味第一次启动新建、第二次读取） | 通过，两次身份一致；这一项解密只信任 `identifier "app.ferrybeam.dev" …`，分区 `teamid:365SB2575S` |
| 正式版读取已存在的 `app.ferrybeam.identity-kek`（已安装用户升级后） | **未测**：按要求不碰这一项 |
| 冒牌程序（ad-hoc 签名、`CFBundleIdentifier` 写成本应用的 ID）在运行时启动 FerryBeam | FerryBeam 照常启动节点，没有退出 |
| 真正的第二个实例 | 1 秒内交接并退出，第一个仍在 |
| 启动页（`test/start_failed_test.dart`，7 个组件测试） | `keychain_unavailable`：中英文说明、没有清除按钮；`identity_key_mismatch`：中英文说明 + "清除本机数据，作为新设备重新开始"，确认框写明后果，取消则数据不动，确认后数据目录被删、节点作为新设备启动；`key_protector` 仍是原来的清除。桥接层单元测试：错 KEK → `identity_key_mismatch`，其他格式 → `key_protector`。真实 `dev` 包：放一个用别的 KEK 封装的 `identity.key`，启动报 `identity_key_mismatch`，数据目录未被改动 |
| "显示窗口"通知按 Bundle ID 区分 | `dev` 包隐藏启动后，发 `app.ferrybeam.show-window` 窗口仍为 0 个，发 `app.ferrybeam.dev.show-window` 后为 1 个 |
| 目录名校验 | `FerryBeam`、`FerryBeam-dev`、`FerryBeam-app.ferrybeam.dev` 接受；空、`.`、`..`、`../x`、`a/b`、`a..b`、`.hidden` 拒绝 |
| `dev` 风味的两个实例端到端 | 配对、双向文字、3 / 120 / 2 MB 哈希一致，直连 |
| 带钩子但不是 `dev` 风味 | 退出码 78，没有建任何目录或文件 |
| 钩子字符串 | 正式包 0 / 7，`dev` 包 7 / 7 |


## 10. iOS 版（2026-11-16，分支 `ios`）

结论：能构建、能装到 iPhone 上运行；与 Mac 的配对、双向文字、双向文件已在真机实测通过（哈希一致），但这次全程走中转，
同一 Wi-Fi 下能否直连取决于"本地网络"权限（见 10.4）。与 Android / Windows / 命令行端的互通由测试工程师的脚本验收。
计划、取舍和没做的事见 `docs/ios.md`，工具链踩坑见 `docs/app-toolchain.md` 第 9 节。

### 10.1 文件

```
ios/
  Podfile                       iOS 15；-dev 配置映射；post_install 给 ferrybeam_bridge 补系统库链接参数（比 macOS 多 Network）
  Runner.xcodeproj              自动签名（团队 365SB2575S，用现有的通配描述文件）；方案 Runner / dev；配置 Debug、Release、Profile 及各自的 -dev
  Flutter/Debug-dev.xcconfig、Release-dev.xcconfig   dev 风味的基础配置（引用 CocoaPods 生成的 -dev 配置）
  Runner/
    AppDelegate.swift           启动网络监听；回到前台时让核心库重查连接；注册 PhoneIntegration；dev 风味在前台时不自动锁屏
    PhoneIntegration.swift      app.ferrybeam/ios 通道：nodeEnvironment（目录、设备名、KEK）、pickFiles、notify、
                                setTransfersActive；launchArgs 只在 dev 风味编进去。BackgroundTime：进入后台时的 beginBackgroundTask
    KeyVault.swift              数据保护钥匙串里的 KEK（为什么与 macOS 不共用代码写在文件开头）
    NetworkWatcher.swift        NWPathMonitor → 桥接库的 ferrybeam_network_changed（与 macOS 同一份代码，多一个 poke）
    FilePicker.swift            "照片 / 文件"菜单，PHPicker 与文档选择器，选中的文件移进 Library/Caches/outbox
    SharedItems.swift           分享扩展留在共享容器里的内容：文件移进 outbox，经 takeInitialShare / onShare 交给 Dart（2026-11-20）
    Runner.entitlements         App Group（$(FB_APP_GROUP)：group.app.ferrybeam / group.app.ferrybeam.dev）
  ShareExtension/               分享扩展（2026-11-20）：ShareViewController.swift、ShareBox.swift（两个 target 共用）、Info.plist、
                                ShareExtension.entitlements、en / zh-Hans 的 Localizable.strings。见 docs/ios.md"分享扩展"
    Info.plist                  显示名 $(FB_DISPLAY_NAME)、FBKeychainAccessGroup、本地网络与相机用途说明、Bonjour 服务类型、
                                （UIFileSharingEnabled / LSSupportsOpeningDocumentsInPlace 已于 2026-11-16 去掉，见第 11 节）
    en.lproj / zh-Hans.lproj    InfoPlist.strings（权限说明）、Localizable.strings（"照片 / 文件 / 取消"）
    PushSupport.swift           APNs 令牌与环境（2026-11-20，docs/ios.md 第 4 步）；Runner.entitlements：aps-environment、App Group
ios/NotificationService/        通知服务扩展：解开推送内嵌的信封显示"设备名：文字"（EnvelopeOpener / NotificationText /
                                NotificationKeyStore，后者 Runner 也编进去）；check/check_opener.sh 在 Mac 上对照核心库样本
lib/platform/ios_push.dart      把 APNs 令牌交给核心库、把开信封密钥和成员名字交给扩展
lib/main.dart                   iOS 的平台枚举、桥接库路径、节点环境；iOS 上 enableMdns = false；带钩子必须是 dev 风味
lib/platform/                   isIOS；app.ferrybeam/ios 通道；iosTestPaths（测试路径解析到数据容器）
lib/ui/shell.dart               传输状态也同步给 iOS（决定后台收尾时长）；启动失败页在 iOS 上用"这台 iPhone"的文案
lib/ui/settings/settings_page.dart  iOS 上"文件保存位置"显示为"“文件” › 我的 iPhone › FerryBeam"（新增 arb 键 settingsDownloadDirIos）
ios/Runner/Assets.xcassets/LaunchBackground.colorset  启动画面和 Flutter 视图的底色，浅色 / 深色两套，深色模式不闪白
lib/l10n/app_*.arb              新增 startFailedKeychainPhone、startFailedIdentityKeyPhone、resetAsNewDevicePhone、resetAsNewDeviceBodyPhone
rust/Cargo.toml、Cargo.lock     显式锁定 libc = "=0.2.189"（mio 随之停在 1.2.4），见 docs/ios.md"依赖问题"
tool/build_test_hooks_ios.sh    构建正式包和带钩子的 dev 包，检查钩子字符串、签名、打印 entitlements；
                                正式包 Runner 的 `nm -u` 里出现 NSHomeDirectory（读测试参数的代码）就失败
tool/make_icons_ios.swift       iOS 应用图标（与其他平台同一图形，满版、无透明通道）
test/ios_test_paths_test.dart   iosTestPaths 的单元测试
test/app_test.dart              pumpApp 加 ios 参数；新增"iOS 设置页显示'文件'里的位置"组件测试
lib/state/outbox.dart           outbox 副本的清理（重新开始、启动时清一小时前的副本）；控制器 AppController(outboxDir:) 调用
test/outbox_test.dart、test/app_controller_test.dart   Outbox 单元测试、控制器层面的清理测试
```

### 10.2 数据位置与行为

| 项 | iOS 上 |
|---|---|
| 数据目录 | `Library/Application Support/FerryBeam`（0700，不进备份），"文件"App 看不到 |
| 收到的文件 | 数据目录的 `files/received/`（见第 11 节） |
| 发出的文件 | 从照片或"文件"选中后移进 `Library/Caches/outbox/<n>/<原文件名>`，发送时核心库再移进 `files/sent/`；重新开始、启动时清理（见 docs/ios.md） |
| 身份私钥 | `identity.key` 68 字节 `FBK1FBS1…`，KEK 在钥匙串（服务名 `<Bundle ID>.identity-kek`，账户 `v1`，访问组 `365SB2575S.<Bundle ID>`） |
| 设备名 | `UIDevice.current.name`，iOS 16 起即"iPhone" |
| 局域网发现 | 关闭（`enable_mdns = false`），原因见 `docs/ios.md` |
| 后台 | 进入后台时申请约 30 秒；有传输时持有到传完或用完，没有传输时 5 秒后交还；被挂起后回到前台自动续传 |
| 通知 | 本地通知，只在不在前台时发，第一次要发时请求权限；系统设了隐藏预览时锁屏只显示"收到新内容" |
| 扫码 | `mobile_scanner`，相机权限说明已写 |
| 粘贴 | 只读文字（`readClipboard` 在 iOS 上不读文件） |
| 从别的应用分享进来 | 分享扩展把内容放进 App Group 共享容器并打开 FerryBeam，FerryBeam 弹出与 Android 相同的"发送给…？"对话框（docs/ios.md"分享扩展"） |

### 10.3 构建、安装、带参数启动

```bash
source scripts/env-macos.sh; cd app
flutter build ios --release                    # build/ios/iphoneos/Runner.app（app.ferrybeam）
tool/build_test_hooks_ios.sh                   # build/hooks/ios/Runner.app（带钩子，dev 风味）+ build/hooks/ios-default/Runner.app（不带）
swift tool/make_icons_ios.swift                # 重新生成应用图标

DEV=82137520-76EA-57A2-8CB9-97911852ABB6       # devicectl 的设备标识
xcrun devicectl device install app --device $DEV build/hooks/ios/Runner.app
xcrun devicectl device process launch --device $DEV --terminate-existing app.ferrybeam.dev -- \
  --data-dir=Library/fbtest/A --device-name=iPhone-A --auto-accept --auto-download \
  --ticket-out=Documents/fbtest/ticket.txt --test-log=Documents/fbtest/A.log \
  "--send-text=hello from iPhone" --send-file=Documents/fbtest/from-iphone.bin --shot-dir=Documents/fbtest/shots
```

- Flutter 在 iOS 上不把进程参数交给 `main(args)`；dev 风味的 Swift 读 `ProcessInfo` 经通道交给 Dart，正式包里没有这段代码。
- **相对路径一律相对于应用的数据容器**（`NSHomeDirectory()`；`$HOME` 在 iOS 应用里为空，工作目录是 `/`）。
- 取回 / 推入文件：
  `xcrun devicectl device copy from --device $DEV --domain-type appDataContainer --domain-identifier app.ferrybeam.dev --source Documents/fbtest/A.log --destination ./A.log`，
  推入用 `copy to`。**推入的文件要放进应用自己建过的目录**：devicectl 新建的目录应用写不进去（`Permission denied`）。
- 列出容器：`xcrun devicectl device info files --device $DEV --domain-type appDataContainer --domain-identifier app.ferrybeam.dev`。
- **不要用 `--console`**：看不到 Flutter 输出（release 进 os_log），而且测试工程师复现到带它启动 dev 包约 1 秒后应用被 SIGKILL。
  所有 `devicectl` 调用都带超时（见 app-toolchain #55）。日志以 `--test-log` 为准；要看系统日志用 Flutter 自带的
  `$FLUTTER/bin/cache/artifacts/libimobiledevice/idevicesyslog -u <UDID> -p Runner`，`DYLD_LIBRARY_PATH` 指向同目录下
  `libimobiledevice`、`libimobiledeviceglue`、`libplist`、`libusbmuxd`、`openssl`；UDID 用 `xcrun devicectl device info details` 里的 `udid`。
- 同一个应用在手机上只能有一个进程，`--terminate-existing` 会结束正在跑的那个（两个人同时用一台手机会互相杀掉）。
- `dev` 风味在前台时不自动锁屏（`isIdleTimerDisabled`）；正式包照常锁屏。
- 本机第一次 `flutter build ios --release` 的 Xcode 阶段 105 秒（Rust 只编 arm64），之后每次约 90 秒。

### 10.4 验证记录（iPhone 16，iOS 27.2.1；Mac 端是 `build/hooks/macos/FerryBeam.app`）

| 项 | 状态 | 证据 / 说明 |
|---|---|---|
| `flutter analyze` / `flutter test` | 已验证 | 无问题；69 通过、1 跳过（Windows 专用的端到端测试） |
| 桥接层 `cargo test --lib`、`cargo clippy --all-targets`、`cargo clippy --target aarch64-apple-ios` | 已验证 | 3 个测试通过；两次 clippy 0 警告 |
| Android / macOS 不受影响 | 已验证 | `cargo ndk -t arm64-v8a check --locked` 0 警告；`flutter build macos --release` 成功，正式包 0 / 7 钩子字符串 |
| 正式包与 dev 包构建 | 已验证 | `tool/build_test_hooks_ios.sh`：两个包 `codesign --verify --deep --strict` 通过；TeamIdentifier 365SB2575S；entitlements 只有 `application-identifier`、`team-identifier`、`get-task-allow`（开发描述文件必带，见 app-toolchain #48） |
| 正式包里没有测试钩子 | 已验证 | 钩子字符串正式包 0 / 7、dev 包 7 / 7；正式包的 Runner 不引用 `NSHomeDirectory`（读参数的代码没编进去）；正式包带 `--data-dir --auto-accept --ticket-out --test-log` 启动：日志里没有参数行，没建任何测试目录，节点在默认目录起来 |
| 桥接库只从应用包加载 | 已验证 | 框架在 `Runner.app/Frameworks/`，Runner 用 `@rpath` 链接，rpath 只有 `/usr/lib/swift`、`@executable_path/Frameworks`、`@loader_path/Frameworks`；Dart 用包内绝对路径打开 |
| 真机安装、带参数启动、节点就绪 | 已验证 | `FB_TEST ready`；票据写到容器 `Documents/fbtest/` |
| iPhone ↔ Mac：配对、双向文字、双向文件 | 已验证 | 配对 2.0 秒；双方都收到对方文字；iPhone→Mac 2 MB、Mac→iPhone 1.5 MB，SHA-256 一致；全程 `via=relay`，约 45 / 23 KiB/s |
| 同一 Wi-Fi 下直连 | 未验证 | 走中转是因为两台设备不在同一网段：iPhone 的地址是 192.168.243.24（Wi-Fi）和几个 10.x / 192.0.0.6（蜂窝），Mac 是公司内网 10.22.113.203（对称型 NAT）。"本地网络"权限老板已对 dev 包和正式包都点了允许 |
| 身份私钥加密 | 已验证 | dev 和正式包的 `identity.key` 都是 68 字节 `FBK1FBS1…`；重启后身份 ID 与文件哈希不变 |
| 钥匙串项 | 部分验证 | 代码只建一项（服务名 `<Bundle ID>.identity-kek`、账户 `v1`、本应用访问组）。iOS 的钥匙串不能从电脑上列出来，"只有这一项"无法直接核对；重启后能读回同一个 KEK 已验证 |
| KEK 打不开身份文件 | 已验证 | 在应用自己的目录里换成别的 KEK 封装的 `identity.key`：报 `identity_key_mismatch`，启动页显示说明和"作为新设备重新开始"，`identity.key` 未被改动 |
| 拿不到 KEK 时拒绝启动 | 未在真机触发 | 桥接层单元测试覆盖（无 KEK → `keychain_unavailable`）；真机上没有办法让钥匙串不可用 |
| 启动画面深色模式不闪白 | 已验证（模拟器） | iPhone 17 Pro 模拟器（iOS 26.3）设为深色后启动 dev 包，启动后 0–2.4 秒内连续 6 张截图都没有亮色像素，第一张就是深色底 |
| 设置页"文件保存位置" | 已验证（模拟器 + 组件测试） | 模拟器上显示"“文件” › 我的 iPhone › FerryBeam Dev"；组件测试覆盖 `Documents` 与其他目录两种情况。模拟器上节点也正常启动（钥匙串可用） |
| 网络变化、后台收尾、通知、扫码、从照片 / 文件选、"文件"App 里看到收到的文件 | 已写未验证 | 需要人在手机上操作（切网络、按 Home 键、扫码、点选）。符号 `_ferrybeam_network_changed` 已导出 |

**分享扩展**（2026-11-20，iOS 26.3 模拟器 iPhone 17，dev 风味的 debug 包；对端是命令行端，offline 策略，直连）：

| 项 | 状态 | 证据 / 说明 |
|---|---|---|
| "照片"里选两张图片分享 | 已验证（模拟器） | 扩展用 `UIWindowScene.open` 打开了 FerryBeam，弹出"Send to Mac-CLI?"列出两张图，点 Send 后命令行端收到，SHA-256 一致 |
| "文件"里分享一个 3 MB 文件、一个 .txt、一个 1 GB 文件 | 已验证（模拟器） | 三个都作为文件收到，哈希一致；.txt 没有被当成文字。1 GB：扩展 `phys_footprint` 峰值 45 MB，FerryBeam 在扩展打开它后 0.5 秒内取走 |
| Safari 分享当前网页、另一个应用分享网址和纯文字 | 已验证（模拟器） | 命令行端收到网址文字和那段文字 |
| FerryBeam 没在运行时分享 | 已验证（模拟器） | 重装后第一次分享：冷启动，经 `takeInitialShare` 取到 |
| 对话框里点"取消" | 已验证（模拟器） | outbox 里没有留下文件；共享容器 `ShareInbox/` 每次取走后都是空的 |
| 打不开 FerryBeam 时的卡片（中文系统） | 已验证（模拟器） | 把扩展的网址改成没注册的再签名：卡片显示"已准备好 / 打开 FerryBeam 就能发送。/ 好"；之后打开 FerryBeam 弹出"发送给"Mac-CLI"？"，发出 |
| 真机 | 未验证 | 签名要机主先建 App ID / App Group（docs/ios.md"分享扩展 · 签名"） |
| `flutter build ios --release --no-codesign` | 已验证 | 正式风味、真机架构编译通过；扩展的 Bundle ID `app.ferrybeam.ShareExtension`、App Group `group.app.ferrybeam`、网址 `ferrybeam`；单独编译扩展 target 没有警告。带签名的 `flutter build ios --release` 失败（Xcode 没登录账号，通配描述文件不带 App Groups），见 docs/ios.md |
| `flutter analyze`、相关组件测试 | 已验证 | 无问题；新增"iPhone：分享进来的文件先给用户看，取消时删掉 outbox 副本"，与原有分享测试一起通过 |

模拟器上的操作用 XCUITest 驱动（临时工程，没进仓库）。

**手工检查清单**（给老板，dev 包或正式包都行）：第一次启动时"本地网络"框的文字（点允许）；"添加设备"里扫另一台设备的二维码
（相机权限框文字）；"+" 弹出"照片 / 文件"，各发一个；在"文件"App → 我的 iPhone → FerryBeam 里看到收到的文件；
传一个大文件时按 Home 键回到桌面，半分钟内传完的应该完成，传不完的回到 FerryBeam 后接着传；FerryBeam 在后台时另一台设备发文字，
应该有通知（第一次会先问通知权限）；切换 Wi-Fi / 蜂窝后两边仍能互发；
分享扩展（签名问题解决后）：在"照片"里选两张图、在"文件"里选一个文件、在 Safari 里分享当前网页、在备忘录里分享一条备忘录，
各点"分享 → FerryBeam"，看 FerryBeam 是否自己打开并弹出"发送给…？"（没打开的话卡片会说"已准备好"，记下来），点发送后另一台收到；
再试一个几百 MB 的视频，看"正在准备…"要多久。

## 11. 收到的文件存在应用内部（2026-11-16，分支 `internal-storage`）

产品决定和核心库接口见 `docs/design.md` 第 14 节、`docs/core-api.md` 第 16 节。本节是应用层的做法。

### 11.1 界面

| 位置 | 行为 |
|---|---|
| 时间线文件卡片（`ui/timeline/entries.dart`） | 图片（按扩展名判断：jpg/jpeg/png/gif/webp/bmp/wbmp/heic/heif，不看对方声明的 mime）显示缩略图（280×180 裁切）；其他显示图标、文件名、大小。整张卡片可点 |
| 点击 | 图片 → 应用内查看器（`ui/files/image_viewer.dart`，见 11.1a）；其他已收到的文件 → 系统预览；系统没有能打开的应用 → "这里打不开这个文件"对话框：用其他应用打开 / 保存 |
| 图片太大 | 先只读图片头（`ui/files/safe_image.dart`，`ImageDescriptor`，不解码像素）：超过 50 MB 或 1 亿像素不在应用内解码，改走系统预览；缩略图不显示 |
| Windows 上的程序类文件 | 系统判为危险的类型（`AssocIsDangerous`）或名单里的类型（78 个扩展名，`ui/files/file_kind.dart` 与 `windows/runner/file_safety.cpp` 同一份）**不打开**（点击和"用其他应用打开"都不行），提示"这个文件可能是一个程序……可以在文件夹里找到它，自己双击打开"，按钮：取消 / 另存为… / 在文件夹中显示。详见 11.5 |
| 已完成文件下方 | 不放按钮；保存 / 另存为…、用其他应用打开都在条目右侧的"…"菜单里 |
| "…"菜单（每条文字、文件、图片右侧都有，`ui/timeline/entry_actions.dart` 一份清单） | 文字：复制、删除；图片：复制图片、保存 / 另存为…、用其他应用打开、删除；其他文件：保存 / 另存为…、用其他应用打开、删除（后两项只对已收到的文件）。删除仍是"从所有设备删除这条"（核心库会一并删掉内部文件），文案已说明。不提供"在文件夹中显示"：那是 FerryBeam 自己的存储目录，用户要的副本靠保存得到 |
| 菜单的样子（`ui/widgets/action_menu.dart`，按平台选，不按窗口宽度） | 电脑：在按钮 / 鼠标处弹出的普通菜单，**没有展开动画**，出现和消失都是即时的（`popUpAnimationStyle: AnimationStyle.noAnimation`）；Android：从底部滑上来的操作面板（200 ms 滑入、150 ms 退出），每行 56 高，最后一行"取消"，点面板外或往下拖关闭；iPhone：iOS 原生样式的操作表（`CupertinoActionSheet`，"取消"单独一块，删除类为红色）。设备页每台设备的"…"也用它 |
| iPhone 上长按时间线里的图片 | 像"信息"、WhatsApp、Telegram：图片浮起（整张图，网格里的方格也显示完整比例，最大 300×420）、背景模糊，下面是 iOS 样式的菜单（`CupertinoContextMenu`，`entries.dart` 的 `_PictureTap`）。收到的图片：复制、共享（系统分享面板）、存储到"照片"、删除（红色）；本机发出的图片只有复制、删除（已在相册里，且文件不在 FerryBeam 的存储里）。看图器里长按和"…"是同一组选项（`entry_actions.dart` 的 `_iPhonePictureActions`）。Android 和电脑不变 |
| 条目里的右键 / 长按 | 不弹我们的菜单（iPhone 上的图片除外，见上一行）。文字条目在所有平台都可选择（`SelectableText`）：选中了文字时右键 / 长按出现系统样式的文字菜单（复制、全选），没选中时什么都不出现；macOS 上右键会先选中鼠标下的词再出菜单（系统惯例）。传输中需要当场决定的按钮（接收、取消、用慢速线路等）仍在条目上 |
| 复制图片 | 图片的"…"菜单和查看器菜单里都有。成功提示"已复制图片"，失败"这张图片没能复制。"。各平台做法见 11.2 的 `copyImage` |
| 拖出（电脑） | 用鼠标按住已收到的文件卡片拖动超过 8 像素，交给系统拖放：拖到桌面 / 文件夹即复制一份，内部保留 |
| 导出后 | 保存 / 另存为 / 拖出成功后调 `mark_exported`；文件超过 100 MB 时弹"已保存。要从 FerryBeam 里删除这个文件，腾出 X 空间吗？"（保留 / 从 FerryBeam 删除 → `delete_stored`） |
| 设置 › 存储空间（`ui/settings/storage_section.dart`） | "FerryBeam 占用了 X"、文件数、设备剩余空间；说明"收到的文件保存在 FerryBeam 里……"；两个按钮"清理 30 天前的文件""清理所有已保存过的文件"：先 `cleanup(dry_run)` 算出"可以腾出 X"，二次确认后才清理；没有可清理的直接提示。原来的"文件保存位置"一行去掉 |
| 提醒 | `storage_usage` 的 `over_limit`（5 GiB）或 `low_space`（剩余不足 10%）为真时，时间线顶部出现一次提示（去清理 / 知道了）。"只提醒一次"记在 `<数据目录>/ui-storage.json`，条件解除后清掉记录，再次满足会再提醒一次。核心库的 `storage_warning` 事件只用来触发重读 |
| 手机发送 | "+"选的文件、Android 分享进来的文件都是应用自己的缓存副本，改用 `send_files_moving`（核心库移进内部）；电脑和测试钩子 `--send-file` 仍用 `send_files` |

### 11.1a 图片查看器

- **打开**：图片从时间线上的缩略图"飞"到全屏（`Hero`，标签 `pictureHeroTag`），黑底在 220 ms 里淡入；先显示缩略图已经解码好的那张
  （`thumbnailImage`，和缩略图同一个缓存键，第一帧就有），清晰图（`ResizeImage` 按 fit 限制长边为屏幕物理像素 ×2、最多 4096）在后台解码好后直接换上。
  放图的框按图片本身的宽高比算出（宽高来自先解码出来的那张），所以从裁切过的缩略图放大时不会跳。左右相邻两张预先解码。
- **关闭**：单击（放大时不关）、Esc、关闭按钮，图片飞回缩略图（180 ms）；触屏上下拖动图片跟手移动、背景变淡，拖过 120 像素或甩得够快就关闭，
  否则弹回。放大时拖动是平移，不关闭；双指捏合不算拖动。
- **菜单**：电脑右键、手机长按图片，或点顶栏的"…"：复制图片、保存 / 另存为…、用其他应用打开、删除（同时间线的"…"）。顶栏保留"保存"按钮。
- **路由**：不透明度为否（拖动时能看到后面的时间线），所以时间线在查看器下面仍然在树里。
- **卡顿的原因（2026-11-17 修）**：① `SafeImage` 每次新建都先用 `FutureBuilder` 等图片头检查的结果，即使早就查过，第一帧也显示"等待中"的内容——
  在查看器里那就是"这张图片无法在这里显示"的破图标，在时间线上是高度为 0 的缩略图（滚动时条目跳动）；现在查过的结果同步可读（`knownSafeToDecode`）。
  ② 查看器打开时从零解码清晰图，期间黑屏，只有一个 160 ms 的淡入，没有复用缩略图。③ 清晰图只限宽度（`cacheWidth`），很高的竖图会按全高解码。
  没有采用 photo_view（两年未发版）、easy_image_viewer（两年未发版）、extended_image（维护中但自带一套图片加载与手势，要替换我们的图片头安全检查），
  问题都在我们自己的代码里。

### 11.2 平台能力（`PlatformServices` 新增，输入是一个本地文件路径）

| 方法 | iOS（`ios/Runner/ReceivedFiles.swift`） | macOS（`macos/Runner/ReceivedFiles.swift`） | Android（`ReceivedFiles.kt`） | Windows（`runner/received_files.cpp`） |
|---|---|---|---|---|
| `setFilesRoot` | 记下 `<数据目录>/files`，只认第一次 | 同左 | 同左 | 同左 |
| `preview` | `QLPreviewController`（关闭 Markup 编辑）；`canPreview` 为否回 `noApp` | `QLPreviewPanel`（窗口接管面板），**显示的是 APFS 克隆副本**（见下） | `ACTION_VIEW` + FileProvider 地址；没有应用回 `noApp` | 先用 `AssocQueryString(ASSOCSTR_PROGID)` 查有没有默认程序，没有回 `noApp`（Windows 11 上 `ShellExecuteEx` 带 `SEE_MASK_FLAG_NO_UI` 也会弹系统的选程序框）；有才 `ShellExecuteEx`；危险类型回 `dangerous` |
| `openWith` | 系统分享菜单 | 能打开此类文件的应用菜单 +"其他…"（`NSOpenPanel` 选应用） | 系统选择器（`createChooser`） | `SHOpenWithDialog` |
| `saveToPhone` | 图片 / 视频：`PHPhotoLibrary` 只写入权限存"照片"；其他或"照片"不收：`UIDocumentPickerViewController(forExporting:asCopy:)`（存储到文件） | — | Android 10+ 图片 / 视频写 MediaStore（`Pictures/FerryBeam`、`Movies/FerryBeam`，无需权限）；其他或旧系统：`ACTION_CREATE_DOCUMENT` | — |
| `pickSaveLocation` | — | `file_selector` 的保存对话框，起始目录"下载"（`downloadsDirectory`） | — | 同左（`FOLDERID_Downloads`） |
| `copyOut` | — | `FileManager.copyItem` 到临时文件再替换；核对隔离标记，缺了按原值补 | — | 后台线程 `CopyFileW` 到临时文件、给临时文件写 `Zone.Identifier`（ZoneId=3）、再 `MoveFileEx` 替换；写不进（FAT32 / exFAT）也算保存成功，回 `unmarked: error N`，Dart 侧记日志 |
| `copyImage`（复制图片，输入是图片路径） | Dart 解码后转成 PNG（长边最多 4096），`UIPasteboard.general.setData(_, "public.png")` | 同 iOS 的 PNG，另在后台线程转一份 TIFF，`NSPasteboard` 同一项里放 `.png` 和 `.tiff` | 不解码：`ClipData.newUri` 放这张图在 FileProvider 里的 `content://` 地址；粘贴的应用由剪贴板服务临时授权读这一个文件。路径同样要在 `files/` 下 | Dart 解码后给两份：`CF_DIB`（32 位，自下而上，透明处铺白）和注册格式 `"PNG"`（保留透明，Office / 浏览器读它），`OpenClipboard` + `SetClipboardData` |
| `dragOut` | — | `NSFilePromiseProvider`：落点给出目录，我们自己复制（同 `copyOut` 的隔离标记处理，重名加"(1)"），只允许复制；结束后给 Flutter 补一个 mouseUp | — | `SHDoDragDrop`（外壳数据对象，只允许复制）；结束后补 `WM_LBUTTONUP`。COM 初始化改为 `OleInitialize` |

**文件名**：另存为的建议名、拖出后的文件名一律用内部文件的名字（路径最后一段，核心库清洗过的），
不用对方声明的 `FileItem.name`（可能含 `/`、`..`、双向文字控制符）；Windows 拖出用的是外壳对象，名字本来就是磁盘上的。
界面上显示文件名（时间线、查看器、通知、Android 前台服务标题）一律用 `FileItem.displayName`：去掉 U+202A–202E、U+2066–2069、U+200E/200F，
防止"invoice<U+202E>fdp.exe"显示成"invoiceexe.pdf"这类伪装。

**macOS Quick Look 的 Markup**：macOS SDK 的 QuickLookUI 头文件里没有 `editingModeFor` 之类的开关（iOS 有，已设 `.disabled`），
而 Markup 会直接存回它显示的文件。所以预览前先在 `$TMPDIR/FerryBeam-preview/<随机>/` 里做一个 `clonefile` 克隆（APFS 上不占空间；
不支持克隆的卷上退回复制），面板显示克隆；预览结束和下次启动时删掉这个目录。实测 `clonefile` 原样保留 `com.apple.quarantine`。

所有原生实现都再核对一次路径：规范化（解开符号链接）后必须在 `<数据目录>/files/` 下、是普通文件、不是 `.fbpart`，否则拒绝。

**隔离标记（macOS）实测**：给源文件打 `com.apple.quarantine = 0081;6755a1b2;FerryBeam;`，`FileManager.copyItem` 复制出的文件原值不变；
`copyfile(COPYFILE_ALL)` 复制出的变成 `0281;<当前时间>;;`（仍有标记，但内容被改写），所以用前者。

**Android FileProvider**：`app.ferrybeam.files`（authority 是 `${applicationId}.files`，dev 测试包是 `app.ferrybeam.dev.files`），`exported=false`、`grantUriPermissions=true`；`res/xml/file_paths.xml` 只开放
`ferrybeam/files/received/` 和 `ferrybeam/files/sent/`。每次只把一个文件的地址放进 intent（`data` + `ClipData`），只给
`FLAG_GRANT_READ_URI_PERMISSION`。交给其他应用的类型按扩展名（`MimeTypeMap`）取。分享入口拒绝本应用自己的提供者（authority 以包名开头），
所以这个提供者的地址分享回 FerryBeam 会被拒。带 `--data-dir` 的测试实例数据目录不在 `files/ferrybeam` 下，FileProvider 给不出地址，预览会失败（只影响测试）。

**iOS 权限**：新增 `NSPhotoLibraryAddUsageDescription`（只写入，中英文）。`UIFileSharingEnabled` / `LSSupportsOpeningDocumentsInPlace`
**已去掉**（主管决定）："文件"App 里不再出现 FerryBeam 文件夹，暴露面更小；导出走"存储到文件"不受影响。

**"清除本机数据 / 作为新设备重新开始"**（老板决定，所有平台一致）：收到的文件随数据目录一起删除，不移动、不保留。
确认框统一文案"这台设备上 FerryBeam 保存的记录、设置和收到的文件都会被删除，无法恢复。已经保存到其他地方的文件不受影响。
之后需要和其他设备重新配对。"（"重新开始"再加一句"建议先在另一台设备的设备列表里移除这台设备"），确认按钮是危险色。
原来区分 Mac / iPhone 的 `resetAsNewDeviceBodyPhone` 删除。

### 11.3 测试

`test/app_test.dart` 组 'received files'、'storage'（FakeBackend）：点文档走系统预览、没有应用时提供"用其他应用打开"、
图片查看器切换与关闭、超限图片走系统预览、电脑另存为（复制 + 记录导出）、取消不动、手机保存大文件后询问并删除 / 保留、
Windows 程序文件不打开、未下载的文件点了不动、手机发送走 `sendFilesMoving` / 电脑不走、存储空间显示、清理 30 天前（dry run 数字、取消、确认）、
没有已保存过的文件时直接提示、只清理已保存过的、5 GB 提醒只出现一次、核心库 `storage_warning` 触发重读、剩余空间不足的提醒和"去清理"。
`test/safe_image_test.dart`：用真实 PNG 文件验证图片头检查，以及查过的结果可同步读取。
组 'entry menus'、'image viewer'：电脑"…"弹出的菜单没有动画（路由时长为 0）、各类条目的菜单项、条目里右键不弹菜单、
手机"…"是底部面板（取消行、选项）、长按文件不弹菜单、长按文字出系统文字菜单、复制图片的成功 / 失败 / 太大不解码、Android 复制图片不解码、
查看器右键菜单与顶栏"…"、手机长按出面板、短拖弹回、长拖关闭。`test/clipboard_image_test.dart`：Windows 位图的头和像素顺序、真实文件转 PNG。

### 11.3a 已定的取舍与待办

- 文件菜单的"删除"仍是"从所有设备删除这条"（核心库一并删除内部文件）；"只删本机这份"只出现在导出后的询问和存储清理里（主管同意）。
- 电脑"另存为"用系统保存对话框（可改名、可确认覆盖）+ 原生复制 + `mark_exported`，不用核心库的 `export`（主管同意）。
- **待办（主管决定本轮不做）**：多个文件一次保存 / 按文件夹（`rel_path`）整体导出；导出大文件的进度；iPad 上把文件拖出；
  iOS 分享菜单里"存储到文件"不记为"已保存过"；
  Windows 拖出后补发 `WM_LBUTTONUP` 的效果未验证（需要人拖）。

### 11.4 构建与本机验证（2026-11-16，接上 core-storage 的桥接层之后）

| 项 | 结果 |
|---|---|
| `flutter analyze` / `flutter test` | 无问题；96 通过、1 跳过（Windows 专用端到端） |
| `flutter build macos --release` / `flutter build ios --release` / `flutter build apk --release --target-platform android-arm64` | 都成功（2 分 43 秒 / 1 分 18 秒 / 2 分 33 秒） |
| `tool/build_test_hooks_macos.sh` / `tool/build_test_hooks_ios.sh` | 都成功；正式包钩子字符串 0 / 7，dev 包 7 / 7；iOS dev 包签名团队 365SB2575S |
| release APK 里的 FileProvider | `aapt2 dump`：`exported=false`、`grantUriPermissions=true`、`app.ferrybeam.files`；路径表只有 `ferrybeam/files/received/` 和 `ferrybeam/files/sent/` |
| iOS 包的 `NSPhotoLibraryAddUsageDescription` | 在 `Info.plist` 里，中英文 `InfoPlist.strings` 都打进包 |
| Mac 双实例（dev 包，`--data-dir`） | A 发 3 MB → B 收到，落在 `B/files/received/<作者前 16 位>-<序号>/small-A.bin`，SHA-256 一致，带 `com.apple.quarantine = 0081;…;FerryBeam;`，直连 |
| 预览、用其他应用打开、保存、拖出、存储空间页、提醒的实际界面操作 | **未验证**：需要人点屏幕（Mac / iPhone 由主管安排）；Android / Windows 本轮不测 |
| Windows 原生代码 | **未编译验证**（这台 Mac 编不了） |

### 11.5 Windows（2026-11-16，Windows 开发机，分支 `windows-verify`）

**编译**：在 Mac 上写的 Windows 原生代码（`received_files.cpp`、`desktop_integration.cpp` 的改动、`main.cpp` 的 `OleInitialize`）在 Windows 上第一次编译就通过
（runner 以 `/W4 /WX` 编译，无警告）。`flutter analyze` 无问题；`flutter test` 起初 2 个失败，都是 `lib/state/outbox.dart` 的 `sweep` 拿
`Directory.list` 的结果（Windows 上用 `\` 拼接）与 `<root>/<名字>` 比较，已改为按文件夹名比较（只有手机用到 outbox，不影响其他平台）。

**"来自网络"标记（Mark of the Web）**

| 文件 | 谁写 | 说明 |
|---|---|---|
| 收到的文件（内部） | 核心库，`finalize_part` 改名前 | `docs/core-api.md` 11.5b |
| 核心库 `export` 的副本（命令行端 `export`） | 核心库 | 同上 |
| "另存为"的副本 | 应用原生侧 `copyOut` | 先写临时文件再改名，最终文件名从出现起就带标记 |
| 拖出的副本 | 资源管理器复制时连同备用数据流一起复制 | 内部文件已带标记；拖到 FAT32 / exFAT 上会丢失（系统行为，未验证） |

**应用层不得给内部文件补写标记**：写备用数据流会改变文件修改时间（实测），核心库随后会认为本机这份被改过、不再提供给其他成员。

**打开前的危险类型判断**（`windows/runner/file_safety.cpp`）：系统接口 `AssocIsDangerous`（系统内置的高危清单，加上注册表里标为"总是不安全"的类型）
**或** FerryBeam 的名单（78 个扩展名：程序与安装包、cmd / PowerShell / WSH / mshta / Python / Git Bash 能执行的脚本、快捷方式与外壳文件、
`.reg .inf .msc .theme .diagcab` 等改系统的、`.chm .hlp .xll` 和 Access 的、`.iso .img .vhd .vhdx` 磁盘映像）。实测 Windows 11 的 `AssocIsDangerous`
不认 `.msix .appx .appinstaller .jar .jnlp .py .sh .rdp .wsb .themepack .diagcab .xll .search-ms` 等约 30 个，所以名单不是多余的。
Dart 侧用同一份名单先判断（不用来回一次），原生侧 `previewFile` / `openWith` 再判断一次，命中回 `dangerous`。
没有采用 `IAttachmentExecute`：它是给邮件客户端"保存附件并执行"用的，结论依赖设置的来源区域和组策略，提示框是系统自己的（文案不受我们控制），
而我们只需要"是否危险"的是非判断、并且从不替用户执行；它的 `Save` 会顺带触发杀毒扫描，但 Defender 的实时防护在文件写入时本来就会扫描。

**文案**：标题"这个文件可能是一个程序" / "This file may be a program"；正文"打开它会在电脑上运行程序，所以 FerryBeam 不会替你打开。如果你确定它没问题，
可以在文件夹里找到它，自己双击打开，Windows 可能还会再提醒你一次。" / "Opening it would run something on your computer, so FerryBeam won't open it for you.
If you're sure it's safe, find it in its folder and open it yourself. Windows may check it with you once more."；按钮 取消 / 另存为… / 在文件夹中显示。
截图 `docs/screenshots/win-storage-program-warning-zh.png`。

**顺带修的**：英文的"作为新设备重新开始"按钮写的是 "Clear this Mac's data"，Windows 上也会显示（`identity_key_mismatch`），改为 "this computer's"。

**检查清单在 Windows 上的状态**（`tool/e2e_windows_files.ps1`，截图 `docs/screenshots/win-storage-*.png`）

| 项 | 状态 |
|---|---|
| 收到的文件在 `<数据目录>\files\received\<作者>-<序号>\`，带 ZoneId=3；发送方原件不带 | 已验证（脚本） |
| 点开普通文件 → 默认程序（`.zip` → 资源管理器） | 已验证（脚本，窗口已关）；`.txt` 等会启动用户编辑器的没有点 |
| 点开没有程序的类型 → "这里打不开这个文件" | 已验证（脚本），`win-storage-no-app-zh.png` |
| 点开 `.exe` → 我们的提示，程序没运行；"在文件夹中显示"打开资源管理器并选中 | 已验证（脚本），`win-storage-program-warning-zh.png` |
| 另存为（对话框由钩子代答）→ 副本哈希一致、带 ZoneId=3、记为已保存 | 已验证（脚本）；**系统保存对话框本身未手点** |
| 大于 100 MB 保存后询问删除 → 删除后条目回到"下载" | 已验证（脚本），`win-storage-export-free-zh.png`、`win-storage-after-free-zh.png` |
| 设置 › 存储空间的统计 | 已截图 `win-storage-settings-zh.png`（3 个文件、占用、剩余空间） |
| "清理 30 天前 / 已保存过的文件"按钮 | 未在 Windows 界面上点（组件测试覆盖流程，核心库清理测试在 Windows 上通过） |
| 重新开始 → 收到的文件全部删除，保存出去的副本还在 | 已验证（脚本），`win-storage-after-reset-zh.png` |
| 拖出到桌面 / 文件夹、拖出后界面不卡在拖动状态 | **未验证**，需人手拖 |
| 存储提醒（5 GB / 剩余不足 10%） | 未在 Windows 上触发（组件测试覆盖） |
| 保存到 FAT32 / exFAT（标记写不进时仍保存成功） | **未验证**（建 FAT32 卷需要管理员权限）；失败路径有原生单元测试 |

## 界面文案规范

2026-11-18 全部界面文案按本规范改写（`app_zh.arb` / `app_en.arb`、iOS / macOS 的 `*.strings` 与 `Info.plist`、Android 的 `strings.xml`）。
本文档前面各节引用的文案是当时的写法，可能与现在不同，以 arb 为准。新增或修改文案时遵守：

- **语气**：书面、简洁、中性，对标 Apple / 微软的简体中文界面。不用口语词和语气词（多半、其实、就行、一下、搞定、没能、连不上、打不开、对不上、啦、哦、呢、吧），不用感叹号，不道歉。
- **句式**：先说状态或结果，再说该做什么，各成一句："无法连接到另一台设备。请确认……"。错误用"无法……""……失败"；确认框标题用问句（"移除“书房台式机”？"），正文写明后果（删除什么、能否恢复、另一台设备会怎样），这些信息不得为了简短而删掉。
- **称呼与指代**：称"你"，能省则省。本机一律"此设备"（特定平台可写"此 Mac""此 iPhone""此电脑"），对端"另一台设备"，再次提到时用"该设备"；不写"这台""那台""本机"。对别的设备做的操作不用"此设备"（按钮写"移除设备"）。
- **操作动词**：中文用"选择"，英文用 select，不写"点""单击"/ tap、click，各平台通用。
- **标点与空格**：界面元素名和设备名用中文引号“”，不用「」；菜单路径用 >（“设备”>“移除设备”）。中文与英文、数字之间加一个半角空格（FerryBeam 已占用 2 GB、30 秒），引号和标点旁不加。省略号用 …。
- **按钮**：2–6 字的动词或动宾短语（允许、拒绝、重试、复制配对码）。按钮、标签、列表副标题这类窄位置的文案改写时不得变长。
- **中文术语**（不要引入新的技术词）：设备、配对、配对码、二维码、添加设备、移除、消息、所有设备、发送给、接收的文件、保存 / 另存为、清理、释放（空间）、存储空间、同步、上线 / 在线、密钥（钥匙串里的）、高级设置。
  "中转""直连""局域网"只出现在高级设置和连接诊断里，主界面说"较慢的线路""更快的线路""同一 Wi-Fi"。
- **英文**：Apple HIG 的语气，美式拼写（recognize、canceled、licenses）。句首大写其余小写（专名 All Devices、Photos、Settings 除外）；短的陈述句，不用分号串句；
  错误用 Can’t… / Couldn’t…；不闲聊（for now、just、stuck、Oops、Got it），不用感叹号；撇号用 ’（测试里的字面量也要用 ’）。
  术语：device、pair / paired（不写 linked）、pairing code、code（二维码）、message、image（不写 picture）、content / item、slow / faster connection（不写 line）、relay（仅高级设置）。
- **两种语言同步改**；改完运行 `flutter gen-l10n`，并更新 `test/` 里按英文文案查找组件的字面量。


## Android 签名（2026-11-20）

release 包（包括带测试钩子的 dev 包）用统一的 FerryBeam 密钥签名，这样 Mac 和 Windows 编出的 APK 可以互相覆盖安装；debug 包仍用各机自己的调试签名。

- 密钥：`ferrybeam-android.jks`（PKCS12，别名 `ferrybeam`，RSA 4096，有效期到 2056 年，SHA-256 指纹
  `D0:D2:46:08:59:61:E9:19:C6:06:EC:6B:06:6A:A0:89:38:93:17:B0:0E:88:40:23:16:E7:EF:0B:E1:64:30:6C`）。
  和写好的 `key.properties` 一起放在机主的同步目录（`各种材料/X.509证书/FerryBeam/`），**不进仓库**；丢了就不能给已安装的用户推送更新，要离线备份。
- 每台开发机把 `key.properties` 复制到 `app/android/key.properties`（已被 git 忽略），把其中 `storeFile` 改成这台机器上密钥的绝对路径
  （Windows 上用正斜杠，例如 `C:/Users/<用户>/SyncFiles/cloud/.../ferrybeam-android.jks`）。
- 没有 `key.properties` 时 release 包退回本机的调试签名（`app/android/app/build.gradle.kts`），可以照常编译，但和别的机器编的包不能互相覆盖。
- 上 Google Play 时这把密钥可以作为"上传密钥"注册（Play 应用签名）。
- 第一次换成新签名时，手机上旧签名的包要先卸载（签名不同不能覆盖安装）。
