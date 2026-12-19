# FerryBeam 应用（Flutter）说明与交接

本文描述 `app/` 的现状（第一期第一阶段：界面外壳 + 假后端 + 平台集成骨架 + 工具链验证）。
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
    main.dart                入口：建 RealPlatformServices、RustLib.init、FakeBackend、runApp
    app.dart                 FerryBeamApp：MaterialApp、主题、语言、AppScope、自截图
    launch_options.dart      启动参数（调试 / 截图 / --minimized）
    backend/
      models.dart            数据类型与事件（对应规格 3–6、8 节）
      backend.dart           抽象接口 FerryBeamBackend（对应规格第 8 节 Node 门面）
      fake_backend.dart      FakeBackend：内存假数据 + 可驱动的模拟
    state/app_controller.dart  AppController：镜像后端状态、把事件变成 Notice
    platform/
      platform_services.dart       抽象接口 PlatformServices + 测试用 NoopPlatformServices
      real_platform_services.dart  真实实现（两个 MethodChannel + 三个插件）
    theme/tokens.dart, theme.dart  颜色 / 字体 / 形状令牌与 ThemeData
    l10n/app_en.arb, app_zh.arb    文案（gen/ 下是生成物，不要手改）
    ui/
      scope.dart             AppScope（InheritedNotifier）与 context.isWide
      shell.dart             AppShell：三页导航（窄屏底栏 / 宽屏侧栏）、Notice 分发、分享入口
      format.dart            字节数 / 时间格式化
      timeline/timeline_page.dart  时间线页：DeviceStrip、列表、Composer、拖放遮罩
      timeline/entries.dart        文字条目、文件条目（各种 FileState 的呈现与操作）
      devices/devices_page.dart    设备页：本机、成员列表、配对请求卡片
      devices/add_device.dart      添加设备：邀请（二维码 + 票据）/ 加入（扫码或粘贴）
      devices/scan_page.dart       扫码页（mobile_scanner）
      settings/settings_page.dart  设置页
      settings/probe_page.dart     "连接自检"页（第一阶段工具链验证用，调 Rust）
      widgets/route_glyph.dart     连接状态图形 RouteGlyph / RouteBadge
      widgets/qr_view.dart, platform_icon.dart, page_frame.dart
    src/rust/                FRB 生成的 Dart 绑定（不要手改）
  rust/                      桥接 crate ferrybeam_bridge（不属于根工作区）
    src/api/probe.rs         暴露给 Dart 的接口（第一阶段只有自检）
    src/runtime.rs           进程级 tokio 运行时
    src/diag.rs              捕获 iroh 的 WARN/ERROR
    src/android.rs           JNI 入口（installContext / networkChanged）
  rust_builder/              FRB 生成的 cargokit 构建插件（Gradle / CMake 调 cargo）
  android/app/src/main/
    AndroidManifest.xml
    kotlin/app/ferrybeam/FerryBeamApp.kt     Application：通知渠道、加载 .so、网络变化回调
    kotlin/app/ferrybeam/NativeBridge.kt     JNI 声明
    kotlin/app/ferrybeam/MainActivity.kt     app.ferrybeam/android 通道：分享、通知、服务、组播锁
    kotlin/app/ferrybeam/TransferService.kt  前台服务骨架 + MulticastLock
    res/                                     图标、字符串（中英）、启动背景
  windows/runner/
    desktop_integration.h/.cpp   托盘、关闭到托盘、单实例、开机自启、通知、app.ferrybeam/desktop 通道
    main.cpp, flutter_window.*   接入上面的类；--minimized、--window=WxH
  test/app_test.dart         FakeBackend 上的组件测试（9 个用例）
  docs/evidence/             Windows / Android 自检的日志节选
  tool/
    link_windows_plugins.ps1 没开"开发者模式"时用目录联接代替符号链接（见 app-toolchain.md）
    make_icons.ps1           生成 Windows .ico 与 Android 旧式启动图标
    shots.ps1                批量启动 Windows 应用并自截图
  docs/screenshots/          截图
```

## 2. 状态管理

没有引入状态管理库。三层：

1. **`FerryBeamBackend`**（`lib/backend/backend.dart`）：唯一的后端接缝。界面层只依赖它。
2. **`AppController extends ChangeNotifier`**（`lib/state/app_controller.dart`）：持有
   `self / circle / items / settings / pairingRequests`，订阅 `backend.events()`：
   - `TimelineChanged` → 重新读最新一页（合并突发事件）；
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
| `createPairingTicket()` | `create_pairing_ticket()` | 返回 `ferrybeam:pair:<base64url>` |
| `join(ticket)` | `join(ticket)` | 对方确认后才完成 |
| `respondPairing(id, accept:)` | `respond_pairing` | |
| `removeMember(id)` / `rename(name)` | 同名 | |
| `sendText(text)` / `sendFiles(paths)` | 同名 | 只引用路径 |
| `timeline({before, limit})` | `timeline(before, limit)` | 新的在前；`before` 是 `ItemId(author, seq)` |
| `download` / `cancel` / `confirmRelay(item, allow:)` / `delete` | 同名 | |
| `settings()` / `setSettings()` | 同名 | `NodeSettings`：中转策略、自动下载上限、下载目录、中转与服务端地址 |
| `setPushToken(token)` / `handlePush(payload)` | 同名 | `payload` 是 FCM data（`t` / `from` / `p`） |
| `events()` | `events()` | 广播流，不重放 |
| `shutdown()` | 同名 | |

事件（`sealed class BackendEvent`）：`TimelineChanged`、`TransferProgress`、`PeerStateChanged`、
`PairingRequested`、`RelayConfirmNeeded`、`BackendError`，**外加规格里没有的 `CircleChanged`**（见下）。

文件条目的本地状态 `FileState`：`remote / queued / transferring / awaitingRelayConfirm /
awaitingDirect / done / local / sourceUnavailable / failed`。界面对每一种都有对应呈现
（`ui/timeline/entries.dart` 的 `_FileStatus`）。

### 对核心库的要求（请转核心负责人）

1. **需要一个"成员变化"事件**。规格的事件列表里没有成员加入 / 移除 / 改名的通知，界面无法知道何时
   重读 `circle()`。Dart 侧已按 `CircleChanged` 处理；也可以并入 `PeerState`，但要能表达"新增 / 消失"。
2. **事件流不重放，状态必须随时可重读**。界面可能在节点运行很久之后才出现（推送唤醒、前台服务），
   所以 `circle() / timeline() / settings()` 以及"待处理的配对请求""待确认中转的条目"都要能查询到，
   不能只靠事件。目前接口里**没有查询待处理配对请求的方法**，建议加 `pending_pairing_requests()`，
   或保证 `events()` 新订阅者能收到仍未处理的请求。
3. **`TimelineItem` 需要带的字段**：`(author, seq)`、时间戳、文件的 `state / received / size /
   bytes_per_second / via(当前路径) / local_path / error`。`TransferProgress` 需要带 `via`
   （进度条颜色按路径着色）。
4. **`Node` 应是进程级单例并自带 tokio 运行时**，`start` 幂等，可从 FRB（Dart）和 JNI（Kotlin）两侧
   拿到同一个实例。理由见 `app-toolchain.md` 第 6 节。
5. **需要 `node.network_changed()`**：Android 上 iroh 无法自己感知网络变化，必须由应用通知
   （对应 `Endpoint::network_change()`）。
6. **FRB 绑定友好**：公开类型尽量是普通结构体 / 枚举（带数据的枚举可以，Dart 侧生成 freezed 类）；
   `events()` 用 `StreamSink<Event>` 形态；错误用带稳定 `code` 的类型，界面按 `code` 本地化。
   不要在接口上暴露 iroh / rusqlite 类型。
7. **密钥保护器**：Android 上若由 Rust 回调 Kotlin（Keystore），回调会发生在 tokio 线程上，需要预先缓存
   ClassLoader / 类引用（见 `app-toolchain.md`）。更简单的替代：由平台层在 `start` 前解包好密钥传入。
8. **Android 发送文件**：分享菜单给的是 `content://`，授权只在 Activity 存活期间有效，所以应用层会先把内容
   **复制**到 `cache/outbox/` 再把路径交给 `send_files`。这与规格第 5 节"只引用不复制"在 Android 上有出入
   （偏离，原因是平台限制）；核心库需要一个"此文件由应用托管、条目删除后可清理"的约定，或由应用层自己清理。

## 4. 运行、测试、截图

每条命令前先加载环境（`. D:\pro\anysend\scripts\env.ps1`）。以下都在 `app/` 下执行。

```powershell
flutter pub get
# 本机没开"开发者模式"时，插件列表变化后 pub get 会报 symlink 错误，执行一次下面的脚本再 pub get：
powershell -File tool\link_windows_plugins.ps1

flutter analyze
flutter test

# 改了 rust/src/api 下的接口后重新生成绑定（codegen 版本必须与 pubspec 中一致：2.13.0）
flutter_rust_bridge_codegen generate
# 改了 arb 后
flutter gen-l10n

# Windows
flutter build windows --debug
build\windows\x64\runner\Debug\ferrybeam.exe [启动参数]

# Android（arm64；cargokit 在 debug 下还会顺带编 x86 / x86_64）
flutter build apk --debug --target-platform android-arm64
adb -s <序列号> install -r build\app\outputs\flutter-apk\app-debug.apk
adb -s <序列号> shell am start -n app.ferrybeam/.MainActivity --es fb_args "--open=probe"
```

启动参数（`lib/launch_options.dart`；Windows 走命令行，Android 走 intent extra `fb_args`）：

| 参数 | 作用 |
|---|---|
| `--minimized` | 启动后不显示窗口，只在托盘（开机自启项使用） |
| `--locale=zh\|en`、`--theme=light\|dark` | 覆盖系统语言 / 主题 |
| `--tab=0\|1\|2` | 首屏：时间线 / 设备 / 设置 |
| `--open=probe\|add` | 启动后打开连接自检页 / 添加设备 |
| `--script=off` | 关闭 FakeBackend 的自动演示脚本 |
| `--shot=<png 路径>`、`--shot-delay-ms=N`、`--quit-after-shot` | 应用把**自己渲染的画面**写成 PNG（不截屏幕），然后可退出 |
| `--window=WxH` | 仅 Windows：窗口逻辑尺寸（看窄屏布局） |

批量截图：`powershell -File tool\shots.ps1`，输出到 `docs/screenshots/`。
Android 截图用 `adb exec-out screencap -p`（只在 FerryBeam 处于前台时）。

注意：Windows 版是**单实例 + 关闭到托盘**。窗口关掉后进程还在，此时再启动只会把旧窗口唤出；
要真正退出用托盘菜单"退出"。调试时如果发现"启动没反应"，先看托盘 / 任务管理器里有没有旧进程。

## 5. 界面设计要点

- **颜色只留给状态**：结构性元素全部是"墨色 + 雾灰"，绿 / 琥珀 / 灰只表示直连 / 中转 / 离线，
  进度条颜色 = 字节当前所走的路径。令牌在 `theme/tokens.dart`（`FbColors` 明暗两套）。
- **`RouteGlyph`**：两点一线表示直连，虚线经过一个中继点表示中转，断线 + 空心点表示离线。
  形状本身携带信息，不依赖颜色。
- **时间线是账本而不是对话**：所有设备都是用户自己的，所以不分左右气泡；"到达的内容"是实底卡片，
  "从本机发出的"是描边卡片。宽屏左侧是"谁 / 何时"栏，窄屏在条目上方。
- **字体**：Atkinson Hyperlegible Next（专门区分 0/O、1/l/I，适合肉眼核对设备 ID 和票据），
  ID / 票据用其等宽版；中文回落到系统字体。字体文件打包在应用里，不联网下载。
- 宽窄布局分界 760 逻辑像素（`FbShape.wideBreakpoint`）。
- 交互约定：拖放、分享菜单、附件按钮选择的文件**立即发送**；粘贴（Ctrl+V）的文件先放进发送框，
  按发送才发（粘贴不如前几种明确）。时间线条目可删除，所以误发可撤回。

## 6. 依赖与选型理由

| 依赖 | 版本 | 用途 | 为什么选它 |
|---|---|---|---|
| `material_ui` | 1.11 | 组件库 | Flutter 3.50 起 Material 已拆到独立包，模板默认用它。本地化委托要用它自带的 `GlobalMaterialLocalizations.delegates`，不是 `flutter_localizations` 里的同名类 |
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

1. 事件多了 `CircleChanged`（规格未列，理由见第 3 节）。
2. Android 上分享进来的文件先复制到应用私有目录再发送（规格第 5 节是"只引用不复制"）。
3. 第一阶段桥接 crate 直接依赖 iroh、不依赖 `ferrybeam-core`（主管要求）。
4. 设置页"下载目录"在 Android 上只读（固定 `Download/FerryBeam`，规格即如此）；Windows 可改。

## 8. 交接清单

状态含义：**已验证** = 实际运行并看到结果；**已写未验证** = 代码已写且能编译 / 构建，但没有实际操作确认；
**未开始** = 没有代码。

### B. 界面外壳

| 项 | 状态 | 说明 |
|---|---|---|
| `FerryBeamBackend` 抽象接口 | 已验证 | 被 FakeBackend 实现并经组件测试使用 |
| `FakeBackend`（设备状态变化、收发文字、文件与进度、配对请求、需确认中转） | 已验证 | 组件测试覆盖：进度推进、中转确认 → 等直连 → 变直连后自动开始、配对请求接受、拖放发送。`join()`、`removeMember()`、`delete()`、自动演示脚本没有测试覆盖 |
| 时间线页（宽 / 窄） | 已验证（Windows 截图 + 测试） | 截图 `windows-timeline-*.png`、`windows-narrow-timeline-zh.png` |
| 设备页 | 已验证（Windows 截图 + 测试） | 改名、移除对话框**已写未验证**（无测试、未手点） |
| 添加设备（二维码 / 票据 / 粘贴加入） | 部分验证 | 测试确认票据显示；截图 `windows-pairing-zh-light.png` 已生成但**我没有逐张检查**；粘贴加入流程已写未验证 |
| 设置页 | 部分验证 | 测试确认切换中转策略写入后端；自动下载上限菜单、改目录、改服务器地址对话框已写未验证；截图已生成未逐张检查 |
| 中英文案、跟随系统 | 已验证（中、英截图各看过） | `--locale` 可强制 |
| 浅色 / 深色 | 已验证（各看过截图） | |
| 组件测试覆盖三个页面主要交互 | 已验证 | `test/app_test.dart` 9 个用例全过；覆盖面见上，**不算充分**：扫码页、改名、移除、删除条目、粘贴暂存、分享入口、通知分发都没有测试 |
| 未检查的截图 | — | `windows-settings-*`、`windows-devices-zh-light`、`windows-timeline-en-dark`、`windows-pairing-zh-light`、`windows-narrow-devices-en-dark` 已生成，我只看了 `timeline-zh-light`、`narrow-timeline-zh`、`devices-en-dark`、`probe` 四张 |

已知的小问题（未修）：
- 窄窗口下的 Windows 仍显示桌面版输入提示（"Enter 发送…"），文字换行，略挤。
- 文字条目里的链接不可点（没有引入 `url_launcher`）。
- "在文件夹中显示"按钮对 FakeBackend 的假路径无意义。

### C. 平台集成 — Windows

代码都在 `windows/runner/desktop_integration.cpp` 与 `lib/platform/real_platform_services.dart`，
应用已构建并多次运行（截图脚本每次都经 `quit` 通道方法退出，所以**通道本身是通的**）。

| 项 | 状态 | 原本的打算 / 如何验证 |
|---|---|---|
| 托盘常驻（图标、左键唤出、右键菜单"打开 / 退出"、关闭窗口 = 隐藏） | 已写未验证 | 手动：启动后看托盘图标；点关闭按钮确认进程仍在；右键菜单两项；Explorer 重启后图标是否恢复（`TaskbarCreated`） |
| 单实例 | 已写未验证 | 手动：运行中再启动一次，应唤出旧窗口且不出现第二个进程。实现：命名互斥量 + 注册窗口消息 |
| 开机自启开关 | 已写未验证 | 设置页开关 → `HKCU\...\Run\FerryBeam = "<exe>" --minimized`。验证：切换后查注册表；重启 / 注销后确认以托盘方式启动。注意调试版路径会被写进注册表，测完记得关掉 |
| 拖放文件到窗口 | 已写未验证（逻辑有测试） | `desktop_drop` 的 `DropTarget` 包在时间线页外层，松开即 `sendFiles`。测试只覆盖了回调之后的逻辑，真实拖放没试 |
| 粘贴剪贴板（文字与文件） | 已写未验证 | 发送框 Ctrl+V：有文件则暂存为附件，否则插入文字（`timeline_page.dart` 的 `_paste`）。需手动验证；另外只在发送框有焦点时生效，全局粘贴没做 |
| 系统通知 | 已写未验证 | 托盘气泡（`Notify`），窗口不在前台时由 `AppShell._onNotice` 触发。验证：最小化后等 FakeBackend 脚本 12 秒时的来信 |

### C. 平台集成 — Android

代码在 `android/app/src/main/kotlin/app/ferrybeam/` 与 `AndroidManifest.xml`。APK 已构建、已装到 Pixel 8（Android 17）并运行。
手机测试时**没有网络**，且大部分时间处于锁屏，所以下面多数入口没有机会实际操作。

| 项 | 状态 | 说明 / 原本的打算 / 如何验证 |
|---|---|---|
| 应用能安装、启动、渲染界面 | 已验证 | 截图 `android-probe-no-network.png`（自检页，中文、深色）。**时间线 / 设备 / 设置三页在真机上没有截图**（手机又锁屏了），窄屏布局只在 Windows 窄窗口和组件测试里看过 |
| 系统分享菜单接收文字 / 单个文件 / 多个文件 | 已写未验证 | 清单里三个 intent-filter；`MainActivity.handleShare` 读 `EXTRA_TEXT` 与 `ClipData` / `EXTRA_STREAM`，在后台线程把内容复制到 `cache/outbox/<n>/<文件名>`，再经 `onShare`（应用已在运行）或 `takeInitialShare`（冷启动）交给 Dart；`AppShell._onShare` 立即发送并提示。验证：从相册 / 文件管理器 / 浏览器分别分享 1 个、多个文件和一段文字，冷启动和热启动各一次。**务必用 release 构建再测一次**（见 `app-toolchain.md` 4.8 的 Intent 校验告警）。没做：outbox 清理、超大文件复制时的进度提示 |
| 二维码显示 | 已验证（Windows） | `QrView`；组件测试确认票据生成。真机上没看过 |
| 扫码配对 | 已写未验证 | `ScanPage`（`mobile_scanner`）；只接受 `ferrybeam:pair:` 开头的码，其余忽略。从未在真机上打开过相机页，相机权限弹窗、识别、返回后自动 `join` 都没验证。注意 `mobile_scanner` 内部仍引用旧的 `flutter/material.dart`；`material_ui` 提供的 `MaterialUiCompatibilityBridge` 已标记弃用，我没有加，若扫码页报找不到 Theme / Localizations，先从这里查 |
| 通知权限 | 已写未验证 | `MainActivity.requestNotificationPermission`（`main.dart` 启动时调用）。这次测试前我用 `adb shell pm grant app.ferrybeam android.permission.POST_NOTIFICATIONS` 直接授了权，所以**系统权限弹窗这条路径没走过**。打算：改成第一次真正需要发通知时再请求，而不是一启动就弹 |
| 发通知 | 已验证（经 dumpsys） | 应用在后台时假后端来了一条文字，`dumpsys notification` 里有 `pkg=app.ferrybeam id=1 channel=arrivals`。通知的外观、点击后回到应用没有肉眼确认 |
| 前台服务骨架 + 进度通知 | 已验证（经 dumpsys） | `TransferService`（`dataSync`）；`AppShell._syncTransferStatus` 把进行中的传输汇总后经 `updateTransferService` 推给它。`dumpsys activity services` 显示 `isForeground=true types=0x00000001`，通知 id=100、渠道 `transfers`、`ONGOING_EVENT`。应用在后台（锁屏）时启动被系统拒绝（`ForegroundServiceStartNotAllowedException`），已被捕获不崩。进度条外观没有肉眼确认；`onTimeout` 没触发过 |
| mDNS 组播锁 | 已验证（拿到锁） | `MulticastLock`；日志 `multicast lock held=true`。现在是启动即持有、从不释放；打算改为"节点运行期间持有"。mDNS 发现本身不在本阶段 |
| 文件保存到"下载/FerryBeam" | 已验证（路径可写） | Rust 用普通路径在该目录写、改名、读、删成功，无需权限。真正的保存逻辑在核心库 |
| 网络变化通知给 iroh | 已写未验证 | `FerryBeamApp.watchNetwork` → JNI `networkChanged`。测试时没有网络可切换 |
| 应用图标、通知小图标、中英文渠道名与分享菜单名 | 已写未验证 | 资源已打进 APK；启动器图标、分享面板里的名称没有肉眼确认 |
| FCM 唤醒 | 未开始（按计划） | 方案见 `app-toolchain.md` 第 6 节 |

真机上遇到、没查清的一件事：在自检页按返回键（`adb shell input keyevent 4`）后 FerryBeam 离开了前台，
没有回到三页外壳。可能是当时手机状态变化，也可能是返回手势处理有问题，**原因未查**。

### 第二阶段接手顺序建议

1. 核心库就绪后，在 `app/rust/Cargo.toml` 加 `ferrybeam-core` 路径依赖，按 `backend.dart` 写 `RustBackend`，
   `main.dart` 里把 `FakeBackend` 换掉（界面层不用动）。
2. 删除 `probe.rs` / `probe_page.dart`（或保留为诊断页，改为读真实 `Node` 的端点）。
3. Android：按 `app-toolchain.md` 第 6 节做 JNI 面、`FirebaseMessagingService`、前台服务承载核心库。
