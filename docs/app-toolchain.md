# 应用工具链验证记录与第二阶段方案

目标：证明"Flutter + flutter_rust_bridge 2.x + 依赖 iroh 的 Rust crate"能在 Windows 和真实 Android 手机上
构建并运行；记录踩到的坑；给出第二阶段"FCM 到达时在没有界面的情况下启动核心库"的方案。

验证日期 2026-11-15。凡是没有实际跑过的结论都标了**未验证**；来自资料而我没有亲自复核的标了**未证实**。

## 1. 结论

| | Windows 11 x64 | Android（Pixel 8，Android 17 / API 37，arm64） |
|---|---|---|
| 含 iroh 的 Rust crate 能构建 | ✔ | ✔（arm64、x86、x86_64 都编过） |
| 应用能启动并加载 Rust 库 | ✔ | ✔ |
| 异步调用：绑定端点，返回 EndpointId | ✔ | ✔ |
| 连上中转并返回中转地址 | ✔ `https://aps1-1.relay.n0.iroh.link./`，5.4 秒 | **未验证**：测试时手机没有任何网络（见 1.2） |
| Rust → Dart 事件流 | ✔ | ✔ |
| 端点是进程级单例（第二次调用 EndpointId 不变） | 未单独测 | ✔ `call_count=2`，ID 相同 |
| Kotlin `System.loadLibrary` 与 Dart FFI 共享同一份 .so 映像 | 不适用 | ✔（见 4.1） |

**一句话**：Windows 全部跑通。Android 上工具链、库加载、JNI、端点绑定、事件流都跑通；
**"在手机上连上中转"这一项没有证据**，原因是手机当时没有网络，不是已知的代码问题，但也不能当作通过。
补测只需一条命令（1.3）。

### 1.1 Windows 证据

`app/docs/evidence/windows-probe-stdout.txt`（应用标准输出，公网地址已打码）、截图 `app/docs/screenshots/windows-probe.png`
（这张是修正本地化委托之前截的，顶部有一条 Flutter 的红色报错横幅，数据区是对的）。关键行：

```
FB_PROBE endpoint_id=1575e683295143db740cd24196eaf38891cd53e175364a4af3d08e4b387a01dd
FB_PROBE relay_url=https://aps1-1.relay.n0.iroh.link./ connected=true
FB_PROBE bound_sockets=0.0.0.0:63653,[::]:63655
FB_PROBE elapsed_ms=5371 call_count=1 android_context_installed=false
FB_PROBE stream event 3: tick #1, up 0 s   （之后每秒一条）
```

观察到但未深究：连上中转约 10 秒后事件流里出现过一次 `relay … connected=false`（当时电脑在手机热点后面，
iroh 报 `IPv4 address detected by QAD varies by destination`，即对称型 NAT）。是否是中转连接抖动**未调查**。

### 1.2 Android 证据

`app/docs/evidence/android-probe-logcat.txt`（按应用 PID 过滤的 logcat 节选）、截图
`app/docs/screenshots/android-probe-no-network.png`（已裁掉系统状态栏）。关键行：

```
D nativeloader: Load …/base.apk!/lib/arm64-v8a/libferrybeam_bridge.so using class loader ns clns-9 …: ok
I FerryBeam: native library loaded, JNI context installed
I flutter : FB_PROBE headless endpoint_id=f591b97a51842bdd6ccda3ef09c5644f1f17a81e85b57cc983904bde16caaeec
I flutter : FB_PROBE headless relay_url=null connected=false
I flutter : FB_PROBE headless direct_addrs=127.0.0.1:52850,[::1]:47206
I flutter : FB_PROBE headless elapsed_ms=20350 call_count=1 android_context_installed=true
I flutter : FB_PROBE headless diag: WARN n0_dns_resolver::system_config: failed to read system DNS configuration, using fallback err=Null pointer in call_method obj argument
I flutter : FB_PROBE headless storage: ok: wrote, renamed, read and removed /storage/emulated/0/Download/FerryBeam/ferrybeam-probe-….txt
I flutter : FB_PROBE headless done, 15 stream events received
I flutter : FB_PROBE elapsed_ms=20001 call_count=2 android_context_installed=true     （界面上的自检页再跑一次，同一个 EndpointId）
```

为什么没连上中转：`adb shell ip -4 addr` 只有 `lo`，`ping 1.1.1.1` 返回 `Network is unreachable`，
Wi-Fi 开着但没有关联任何网络（昨晚手机和电脑在同一个手机热点 172.20.10.x 上，测试时电脑已在
192.168.1.100，手机没有跟过来）。iroh 的表现与"没有网络"一致：只枚举到回环地址、DNS 解析全部失败、
20 秒超时后返回、**没有崩溃、没有卡死**。我没有去改手机的网络设置。

应用启动时手机处于锁屏状态，我没有解锁；`am start` 仍然把 Activity 和 Dart 跑了起来，所以拿到了上面的日志。
后来手机被解锁（不是我做的），FerryBeam 在前台，才截到了图。

### 1.3 补测方法（手机连上任意能上网的 Wi-Fi 后）

```powershell
. D:\pro\anysend\scripts\env.ps1
adb -s 41130DLJH001A7 shell am start -n app.ferrybeam/.MainActivity --es fb_args "--open=diagnostics"
# 等 30 秒
adb -s 41130DLJH001A7 logcat -d --pid=$(adb -s 41130DLJH001A7 shell pidof app.ferrybeam) | Select-String FB_PROBE
```

通过标准：`relay_url=https://…  connected=true`；`direct_addrs` 里有 Wi-Fi 网段地址；
`diag` 里**没有** `failed to read system DNS configuration`。同时请留意三件事（都是**未验证**）：

1. 有网络时系统 DNS 能否经 JNI 读到（没读到会静默回退到公共 DNS，功能可用但在只有内网 DNS 的环境会出问题）。
2. 网络接口枚举在 Android 17 上是否完整（`direct_addrs` 是否包含 wlan0 的地址）。
3. 切换 Wi-Fi / 关开 Wi-Fi 后，logcat 是否出现 `network change forwarded to iroh`，以及地址是否更新。

## 2. 版本

Flutter 3.50.0 / Dart 3.14.0；AGP 9.3.1、Gradle 9.5、KGP 2.4.20；compileSdk / targetSdk 36，minSdk 24；
NDK 28.2.13676358；JDK 21；Rust 1.100.0；MSVC 14.44（VS 2022 Build Tools 17.14）；
flutter_rust_bridge 2.13.0（crate 与 codegen 同版本）；iroh 1.4.1（netwatch 0.19.3、netdev 0.46.3、ring 0.17.14、jni 0.22.4）。

## 3. 桥接 crate 的做法

- `app/rust`（crate 名 `ferrybeam_bridge`）有自己的空 `[workspace]`，不属于根工作区。
- **TLS 后端 ring**：`iroh = { version = "1.4", default-features = false, features = ["tls-ring", "portmapper"] }`。
  `cargo tree --target all -i aws-lc-rs` 确认依赖树里没有 aws-lc；两个平台的构建都不需要 NASM / CMake。
  依赖树里有 `rustls-platform-verifier`（reqwest 0.13 带进来的），但 iroh 用 `tls_backend_preconfigured`
  传入自己的 rustls 配置、默认用内置 WebPKI 根证书，所以不需要在 Android 上初始化平台校验器
  （读源码得出，**运行时未验证**，因为手机没网）。
- **自带 tokio 运行时**（`src/runtime.rs`，进程级 `OnceLock<Runtime>`）：所有长生命周期的东西跑在它上面，
  而不是 FRB 自己的执行器上。这样端点的寿命是"进程"，不是"某个 Dart isolate"。
- **端点是 Rust 全局**（`tokio::sync::OnceCell<Endpoint>`），接口函数只是去拿它。第二阶段 `Node` 照此办理。
- 暴露的接口（`src/api/probe.rs`）：`probe_iroh(wait_relay_secs) -> IrohProbe`（异步），
  `watch_probe(sink: StreamSink<ProbeEvent>, ticks)`（流；`ProbeEvent` 是带数据的枚举，用来顺便验证 freezed 链路），
  `probe_download_dir(dir)`（验证下载目录可用普通文件路径读写改名）。
- `src/diag.rs`：一个 tracing Layer，把 iroh 的 WARN / ERROR 收进内存返回给界面，并转发到 `log`
  （FRB 的 `setup_default_user_utils` 会把 `log` 接到 logcat / stdout）。
- release profile 明确 `panic = "unwind"`：iroh 文档写明，Android 上若没装 JNI 上下文，它靠捕获 panic 来回退 DNS，
  `panic = "abort"` 会直接崩。**核心库和应用的 release 配置都不要设 `panic = "abort"`。**

## 4. Android 上的要点

### 4.1 库加载与 JNI 上下文（已验证）

iroh 的默认 DNS 解析器在 Android 上通过 JNI 读 `ConnectivityManager.getLinkProperties().getDnsServers()`，
需要 `ndk_context` 里有 JavaVM 和 Context。只经 Dart FFI（`DynamicLibrary.open`）加载 .so 时 `JNI_OnLoad`
不会执行，也拿不到 Context。做法：

- `FerryBeamApp.onCreate()`（**Application，不是 Activity**，因为第二阶段进程可能被推送拉起、没有 Activity）里
  `System.loadLibrary("ferrybeam_bridge")`，然后调 native 方法 `NativeBridge.installContext(applicationContext)`；
- Rust 侧 `Java_app_ferrybeam_NativeBridge_installContext`（`src/android.rs`，jni 0.22 的 `EnvUnowned::with_env` 写法）
  取 JavaVM、对 Context 建全局引用（故意泄漏），调 `iroh::dns::install_android_jni_context(vm, ctx)`。
  iroh 文档里的 `JNI_OnLoad` 示例把 `reserved` 指针当 Context 传，那个指针是空的，不要照抄。

**同一份映像**：Kotlin 侧在 `installContext` 里置了一个 Rust 静态变量，之后 Dart 经 FRB 调用读到
`android_context_installed=true`。这证明 `System.loadLibrary` 与 Dart FFI 拿到的是同一个已加载的 .so，
Rust 全局状态在两条调用路径之间共享。第二阶段"Kotlin 直接经 JNI 调核心库"的方案就建立在这一点上。

### 4.2 DNS

没有活动网络时 `getActiveNetwork()` 返回 null，解析器记一条
`failed to read system DNS configuration, using fallback err=Null pointer in call_method obj argument` 后回退，不崩（已验证）。
有网络时能否读到系统 DNS：**未验证**。若第二阶段发现读不到，可用 `Endpoint::builder(..).dns_resolver(DnsResolver::builder()…)` 自行指定。

### 4.3 网络变化通知

netwatch 在 Android 上的路由监视器是空实现（源码注释 "Very sad monitor. Android doesn't allow us to do this"），
iroh 不会自己发现网络变了，需要应用调用 `Endpoint::network_change()`。已实现：
`FerryBeamApp.watchNetwork()` 注册 `ConnectivityManager.registerDefaultNetworkCallback`，在
`onAvailable / onLost / onLinkPropertiesChanged` 时调 `NativeBridge.networkChanged()` → Rust 在自己的运行时里
`endpoint.network_change().await`。**代码已构建并随应用运行，但效果未验证**（测试时没有网络可切换，日志里没有出现转发记录）。
核心库需要提供等价的 `node.network_changed()`。

### 4.4 网络接口枚举

netdev 在 Android 上先试 netlink（不 bind），失败回退 `getifaddrs`；netwatch 取默认路由时会执行
`/system/bin/ip route`（Android 文档说应用拿不到这类信息，**未证实**在 Android 17 上的实际结果）。
本次只观察到：无网络时枚举结果是回环地址，与 `adb shell ip addr` 一致，没有报错。有 Wi-Fi 时的结果**未验证**。

### 4.5 权限与清单

`INTERNET`（Flutter 只在 debug 清单里加，必须自己加到 main）、`ACCESS_NETWORK_STATE`（读 DNS 用）、
`ACCESS_WIFI_STATE` + `CHANGE_WIFI_MULTICAST_STATE`（组播锁）、`POST_NOTIFICATIONS`、
`FOREGROUND_SERVICE` + `FOREGROUND_SERVICE_DATA_SYNC`、`CAMERA`（扫码）。
Android 17 的 `ACCESS_LOCAL_NETWORK` 运行时权限据资料只对 targetSdk 37 强制（**未证实**，targetSdk 36 下局域网直连是否受影响**未验证**）。

mDNS 需要 `WifiManager.MulticastLock`：已实现（`TransferService.kt` 里的 `MulticastLock` 对象），
日志 `multicast lock held=true` 确认拿到了锁；mDNS 发现本身**未验证**（本阶段桥接 crate 没接 mDNS）。

### 4.6 下载目录（已验证）

Rust 用普通文件路径在 `/storage/emulated/0/Download/FerryBeam/` 下创建目录、写 `.fbpart`、改名、读回、删除，
全部成功，不需要任何存储权限（targetSdk 36，Android 17）。所以规格第 5 节的断点续传流程可以直接用路径实现，不必走 MediaStore。
已知的平台行为（**未验证**）：应用卸载重装后，旧安装留下的文件不再归它所有，不能改名 / 覆盖 / 续传。

### 4.7 后台启动前台服务被拒（已观察到）

应用在锁屏状态下被 `am start` 拉起时，Dart 侧（假后端有进行中的传输）调用 `startForegroundService`，系统抛出：

```
W FerryBeam: android.app.ForegroundServiceStartNotAllowedException: startForegroundService() not allowed: service app.ferrybeam/.TransferService
```

连续 16 次，都被 `TransferService.update` 的 try/catch 接住，没有崩。手机解锁、Activity 到前台后服务正常启动
（`dumpsys activity services` 显示 `isForeground=true types=0x00000001`，即 dataSync，通知在 `transfers` 渠道）。
这正是第 6 节要处理的限制：**没有豁免时，后台不能启动前台服务**。

### 4.8 其他

- Flutter 3.50 对入口 Intent 做了更严格的校验，logcat 有一条：
  `Intent verification failed: The intent … was not sent by this app. This intent will be IGNORED in release builds`。
  这次是 adb 带 `fb_args` 启动触发的。**系统分享菜单（别的应用发来的 ACTION_SEND）在 release 构建里是否受影响未验证**，
  接手做分享功能的人必须用 release 构建实测一次（我们的分享处理在 `MainActivity` 里直接读 Intent，不经 Flutter 的 Intent 解析，
  理论上不受影响）。
- debug APK 约 169 MB（三个 ABI 的未优化 .so）。release 体积未测。

## 5. 踩到的坑与解决办法

| # | 现象 | 原因 | 解决 |
|---|---|---|---|
| 1 | `flutter pub get` / `flutter build windows` 报 `Building with plugins requires symlink support … enable Developer Mode` | 本机没开"开发者模式"，非管理员不能建符号链接；Flutter 要在 `windows/flutter/ephemeral/.plugin_symlinks` 下为每个 Windows 插件建链接 | `app/tool/link_windows_plugins.ps1`：读 `.flutter-plugins-dependencies`，用**目录联接**（不需要权限）建好同名链接。Flutter 工具发现已有链接且目标一致就不再重建。**插件列表每变一次要重跑一次**（先 pub get 失败 → 跑脚本 → 再 pub get）。根治办法是开开发者模式，需要管理员，请主管决定 |
| 2 | `flutter_rust_bridge_codegen integrate` 中途失败 | 它内部执行 `flutter pub add`，撞上第 1 条 | 只留下了 `rust_builder/`（cargokit）。Rust crate、`flutter_rust_bridge.yaml`、依赖项是手工补的。另外 `--no-write-lib` 本来就不会生成 Rust crate 和 yaml，不要用它 |
| 3 | `flutter analyze` 报 cargokit 里几十个错误 | integrate 没走到"把 cargokit 排除出分析"那一步 | `analysis_options.yaml` 排除 `rust_builder/**`、`lib/src/rust/**`、`lib/l10n/gen/**` |
| 4 | codegen 报 `MissingDep: Please add freezed to your dev_dependencies` | Rust 侧有带数据的枚举 | 加 `freezed_annotation`、`freezed`、`build_runner`。在 Dart 3.14 下解析和生成都正常 |
| 5 | codegen 首次运行报 `file not found for module frb_generated` | `lib.rs` 里写了 `mod frb_generated;` 但文件还没生成 | 先建一个空的 `rust/src/frb_generated.rs` |
| 6 | 安装 codegen、编译 Rust 构建脚本都需要 MSVC | `cargo install` 和 build.rs / 过程宏是给主机编译的 | 等 Build Tools 装好。Android 目标本身用 NDK 的 clang 链接，但主机侧仍离不开 MSVC |
| 7 | Windows 构建失败：`flutter_local_notifications_windows … Cannot open include file: 'atlbase.h'` | 该插件的 Windows 实现依赖 ATL，Build Tools 的 C++ 工作负载默认不含 | 去掉 `flutter_local_notifications`，通知改为原生实现（见 `docs/app.md` 第 6 节）。若以后要用它，需要在 VS Installer 里加装 "C++ ATL" 组件 |
| 8 | 运行时整页红字 `No MaterialLocalizations found` | Flutter 3.50 把 Material 拆到了 `material_ui` 包；gen-l10n 生成的 `L10n.localizationsDelegates` 引用的是 `flutter_localizations` 里给旧 `flutter/material.dart` 用的委托 | `localizationsDelegates: [L10n.delegate, ...GlobalMaterialLocalizations.delegates]`，其中 `GlobalMaterialLocalizations` 来自 `material_ui` |
| 9 | Android 构建失败：`:mobile_scanner:compileDebugKotlin … Could not close incremental caches in D:\…\build\…` | 工程在 D:，pub 缓存在 C:，Kotlin 增量编译缓存不能跨盘符 | `android/gradle.properties` 加 `kotlin.incremental=false` |
| 10 | 指定了 `--target-platform android-arm64`，cargokit 仍然编了 x86 和 x86_64，并且**自动执行了 `rustup target add i686-linux-android`** | cargokit 在 debug 构建里固定加上模拟器 ABI | 无害但要知道：首次 Android 构建 Rust 部分约 3.5 分钟；主机上多了一个 Rust target（这是对工具链状态的改动，特此说明） |
| 11 | 担心 cargokit 的 Gradle 脚本不兼容 AGP 9 | `rust_builder/android/build.gradle` 还是 Groovy、声明的 classpath 是 AGP 7.3 | **实际没有问题**：在 Flutter 模板默认的 `android.newDsl=false`、`android.builtInKotlin=false` 下原样可用，没有改它 |
| 12 | `tray_manager` / `window_manager` 最新版不在 Windows 插件列表里 | 2026-11-12 起改用 `nativeapi` + 构建钩子 | 没用它们，托盘等写在 runner 里 |
| 13 | `desktop_drop` 解析到 0.8.4 而不是 0.9.2 | 0.9 要求 `cross_file ^0.4`，与 `file_selector` 冲突 | 接受 0.8.4 |
| 14 | 自写的 `.ico` 生成脚本第一次只写出文件头 | PowerShell 把函数返回的 `byte[]` 拆成了对象数组 | `return , [byte[]]$ms.ToArray()` |
| 15 | runner 里先 `#include <shellapi.h>` 再 `<windows.h>` 编译报一串语法错 | 头文件顺序 | `windows.h` 在前 |

没有遇到的问题：NDK 28.2 下 ring 的交叉编译（cargokit 自己设好了 CC / AR，没有手工配置）；AGP 9 与 `mobile_scanner 7.5`、`file_selector_android`、`pasteboard`、`desktop_drop` 的兼容。

## 6. 第二阶段：FCM 到达时在没有界面的情况下启动核心库

这一节的资料部分来自一次专门的文献调研（读了 flutterfire、flutter_rust_bridge、bionic、Android 官方文档）；
我本人只复核了其中与本仓库代码直接相关的部分，其余按"资料结论"引用，不确定处保留了**未证实**标记。
本阶段没有 Firebase 项目，**整节方案未经运行验证**，只有 4.1（同一映像）和 4.7（后台启动被拒）两条是本次实测到的事实。

### 6.1 约束

1. **执行窗口短**。Firebase 现行文档对 `onMessageReceived` 只说"几秒到 10 秒"，长任务要另行安排；
   旧文档里的"20 秒"在现行英文页已找不到（**未证实**）。所以 `handle_push` 不能假设超过约 10 秒。
2. **高优先级会被降级**。如果高优先级消息长期不产生用户可见的通知，FCM 会把它们降为普通优先级（按 7 天行为判定）。
   降级后既不保证及时到达，也**不再有后台启动前台服务的豁免**。可用 `RemoteMessage.getPriority()` 对比 `getOriginalPriority()` 判断。
3. **后台启动前台服务默认禁止**（Android 12+，本次已实测到异常，见 4.7）。"收到高优先级 FCM"是官方列出的豁免之一；豁免窗口多长文档没写（**未证实**）。
4. **前台服务类型**：`dataSync` 无运行时前提，但 Android 15+ 每 24 小时累计最多 6 小时，到点系统调 `Service.onTimeout(int, int)`，
   几秒内不停止就抛异常；用户把应用带到前台会重置计时。`connectedDevice` 需要 `CHANGE_WIFI_MULTICAST_STATE` 等权限之一，
   语义是"与本地连接的设备传数据"，经公网中转的传输是否算数要看 Play 审核（**未证实**）。
   "用户发起的数据传输作业"（UIDT）必须在应用可见时调度，由推送触发的场景不适用。
5. **用户强行停止应用后收不到推送**（资料结论，**未证实**原文）。
6. **FRB 与多 isolate**：每个 isolate 都要自己 `RustLib.init()`；`#[frb(init)]` 每个 isolate 各跑一次，必须幂等；
   Rust 的 `static` 是进程级的，多个 isolate 共享；isolate 结束后往它的 `StreamSink` 发送只会返回错误，不会崩。

### 6.2 三条路线

| | 路线 1：`firebase_messaging` 插件的后台 isolate | 路线 2：自写 Kotlin `FirebaseMessagingService`，经 JNI 直接调 Rust | 路线 3：前台服务自带一个 FlutterEngine 跑 Dart |
|---|---|---|---|
| 推送到达后要启动什么 | 一个新的 FlutterEngine + Dart isolate（插件源码：进程存活期间常驻、不销毁），再 `RustLib.init()` | 只加载 .so（Application 里已加载） | FlutterEngine + Dart isolate |
| 冷启动代价 | 引擎 + Dart 快照 + FRB 初始化，占用本就只有约 10 秒的窗口 | 最小 | 同路线 1 |
| isolate 问题 | 应用在后台且进程活着时，"主 isolate + 后台 isolate"并存，两边都会触碰同一个 `Node` | 无 | 同路线 1 |
| 构建风险 | `firebase_core` 已发布版本在 AGP 9 下有已知问题（flutterfire issue #18919，修复已合入主干但截至调研时未发布；Flutter 3.50 + AGP 9.3 下是警告还是失败**未证实**） | 只依赖 Google 的 `firebase-messaging` Android SDK，不经 Flutter 插件 | 依赖 `flutter_foreground_task` 等，AGP 9 兼容**未证实** |
| 额外工作 | 少 | 一层很薄的 JNI（约 5 个函数）+ Kotlin 服务 | 多一个引擎的内存与生命周期管理 |

### 6.3 建议：路线 2 作主干，界面仍用 FRB

```
FCM ──► FerryBeamMessagingService.onMessageReceived   (Kotlin，无 Flutter)
          │ 1. 记录 getPriority()
          │ 2. NativeBridge.handlePush(dataDir, payloadJson)        ── JNI，同步，目标 < 8 秒
          │        Rust：全局 Node（没启动就启动）→ node.handle_push()
          │        返回：{ 有无待传文件, 要显示的通知文本 }
          │ 3. 有待传文件且优先级仍为 HIGH：startForegroundService(TransferService)
          │    否则：只发一条普通通知（"有 N 个文件待接收"），等用户点开
          ▼
TransferService (dataSync)                                           (Kotlin)
          │ 持有进程；定时或经 JNI 回调读取 Rust 的传输进度，更新通知
          │ onTimeout → 通知 Rust 暂停传输（.fbpart 保留）→ stopSelf
          ▼
MainActivity / Flutter（可有可无）
            RustLib.init() → RustBackend 拿到的是**同一个全局 Node**，订阅事件即可
```

要点与依据：

1. **`Node` 放在 Rust 进程全局里**（`OnceLock<Arc<Node>>` + 幂等的 `ensure_started(config)`），自带 tokio 运行时。
   FRB 接口和 JNI 接口都只是"拿到全局 Node 再调方法"。依据：4.1 已实测 Kotlin 加载与 Dart FFI 共享同一映像；
   本阶段的端点就是这样做的，第二次调用拿到同一个 EndpointId。
2. **库加载和 Context 安装放在 `Application.onCreate`**（已这样做）。推送拉起进程时没有 Activity，放在 Activity 里会漏掉。
3. **JNI 面保持很小**：`ensureStarted(dataDir, deviceName, …)`、`handlePush(payload)`、`networkChanged()`（已有）、
   `transferSnapshot()`（给通知用）、`pauseAll()`（给 `onTimeout` 用）。其余功能全部走 FRB。
4. **每条推送都产生用户可见的东西**（进度通知或"收到新内容"通知），既是产品需要，也是避免被降级的条件。
5. **密钥保护器**：Android Keystore 只能从 Java 调。两种做法：(a) Kotlin 在 `ensureStarted` 前用 Keystore 解包好设备私钥，
   把明文字节经 JNI 传给 Rust（简单，推荐）；(b) Rust 回调 Kotlin。选 (b) 的话要注意回调发生在 tokio 线程上，
   线程要 attach，且 `FindClass` 在非 Java 线程上用的是系统类加载器、找不到应用的类，必须在加载时缓存类或 ClassLoader 的全局引用。
6. **配置来源**：无界面启动时没有 Dart，`Node::start` 需要的数据目录、设备名、服务端地址必须能从 Kotlin 侧拿到。
   建议核心库把这些持久化在数据目录里，`ensureStarted` 只需要 `dataDir`（Kotlin 用 `context.filesDir`）。
7. **界面出现得晚不丢状态**：事件流不重放，所以核心库要保证状态可重读（见 `docs/app.md` 第 3 节对核心库的要求 2）。

路线 1 可以作为备选（代码更少），前提是先在 Flutter 3.50 + AGP 9.3 下用已发布的 `firebase_core` 做一次构建验证，
并且同样把 `Node` 放在 Rust 全局里。路线 3 不建议。

### 6.4 风险与建议的验证实验（按优先级）

1. **冷启动耗时**：进程被杀状态下，从高优先级 data 消息到达到 `handle_push` 返回（加载 .so + 起运行时 + 打开 SQLite +
   iroh 绑定 + 拉信箱）要多久。本次测得"绑定端点 + 等中转"在 Windows 上 5.4 秒；Android 无网络数据。若接近 10 秒，
   `handle_push` 要拆成"先解密内嵌信封并写库（快）→ 其余放到前台服务里做"。
2. **后台启动 `dataSync` 前台服务**：高优先级时是否成功；用普通优先级消息模拟降级，确认走的是"只发通知"分支而不是异常。
3. **6 小时上限**：`onTimeout` 触发后暂停传输、之后续传是否正常（可用 `adb shell device_config put activity_manager data_sync_fgs_timeout_duration` 缩短，**未证实**该调试开关在 Android 17 上仍可用）。
4. **Doze / 应用待机下的网络**：前台服务期间 iroh 的 UDP 直连与中转是否稳定；资料里提到 iroh 在蜂窝网络下有直连掉线的未关闭 issue（**未证实**）。
5. **厂商机型**：以上都是 Pixel 的行为，国产定制系统对后台和推送另有限制，不在第一期验证范围。
6. 先把 1.3 的补测做掉：Android 上连中转、读系统 DNS、接口枚举、网络变化通知，这四项现在都还是未验证。

## 7. 第二阶段（接入核心库）遇到的坑

| # | 现象 | 原因 | 解决 |
|---|---|---|---|
| 1 | 端到端测试全部通过后 `flutter test` 进程卡住不退出 | `RustBackend.shutdown` 里 `await` 了 FRB 事件流订阅的 `cancel()`，它在原生端口上一直等 | 先 `node.shutdown()`，再不等待地取消订阅（Rust 侧的转发任务在节点关闭后自行结束） |
| 2 | 冷启动分享（`ACTION_SEND` 拉起应用）报 `node not started`，分享内容丢失 | `AppShell` 在节点启动完成前就处理了初始分享 | `AppController.whenReady`；`_onShare` 先等它 |
| 3 | `Start-Process … -ArgumentList` 传的 `--send-text=hello from A` 只剩 `hello` | Windows PowerShell 5 把数组用空格拼接、不加引号 | 含空格的参数自己加双引号（见 `tool/e2e_windows.ps1` 的 `Q`） |
| 4 | `adb shell input text <票据>` 输进去的票据是错的 | 手机上的中文输入法把 `:` 换成全角、吞掉重复字母 | 加入改用 `fb_args --join=`；粘贴路径留给人工检查 |
| 5 | shell 发的 `ACTION_SEND` 带 `content://media/…` 或 `content://com.android.externalstorage.documents/…`，应用读时 `SecurityException` | shell 不能替这些 provider 授权 | 自动化只能用 `file://` 指向应用私有目录（debug 构建用 `run-as` 放文件）；`content://` 路径人工测 |
| 6 | `am start` 无法发多文件分享 | `am` 没有 `Uri` 列表类型的 extra 参数 | 人工测 |
| 7 | `adb push` 到 `/sdcard/Android/data/app.ferrybeam/files/` 的文件应用读不了（EACCES） | FUSE 下文件归 shell 所有 | 同第 5 条 |
| 8 | logcat 被 `jni` crate 的 trace 日志刷屏（每次 JNI 调用多行） | FRB 默认 logger 不限级别 | `init_app` 里 `log::set_max_level(Info)` |
| 9 | `networkChanged` 在应用启动时被调用，但 Rust 侧的日志看不到 | 那时 FRB 的 logger 还没装上（Dart 尚未初始化） | Kotlin 侧也打一行 `network changed (…)` |
| 10 | 分享读失败时 `cache/outbox/` 下留下空目录 | 先建目录再读 | 失败时删除该目录 |
| 11 | PowerShell 5 用 `>` 保存 `adb exec-out screencap -p` 得到坏 PNG | `>` 按 UTF-16 文本写 | 用 bash 重定向 |

补测结果（第一阶段 1.3 节的未验证项）：手机连上 Wi-Fi 后，核心库端点不到 1 秒连上 `https://aps1-1.relay.n0.iroh.link./`；
直连地址包含 wlan0 的 `192.168.1.111`、公网 IPv4 与两个 IPv6；日志里**没有** `failed to read system DNS configuration`
（经 JNI 读系统 DNS 成功）。网络切换后的效果仍未验证（不能改手机网络设置）。

release 体积：arm64 单 ABI 的 release APK 52 MB；debug APK（三个 ABI、未优化）约 250 MB。

### 7.1 第三轮（适配修复后的核心库）补充

| # | 现象 | 解决 |
|---|---|---|
| 12 | 新增事件变体后桥接 crate 编译失败（`non-exhaustive patterns: Event::UploadProgress`） | 映射新变体后重跑 `flutter_rust_bridge_codegen generate`；Dart 侧 `switch` 同样要补分支（analyzer 会报） |
| 13 | 想看 iroh 的路径选择日志，但桥接层只转发 INFO | `diag.rs` 改为按 `target=level` 指令过滤（默认 `info` + `QUIET_LOG_DIRECTIVES`），启动参数 `--log=iroh=debug`；Windows GUI 进程没有控制台，当时用 `--log-file=` 写文件（2026-11-17 起日志总写 `<数据目录>/logs/ferrybeam.log`，该参数已删除）。路径事件在 `iroh::_events::path::*` |
| 14 | release 构建不能 `run-as`，手机上没法放一个"手机原创"的测试文件 | 测试钩子 `--send-generated=NAME:MiB:SEED` 在手机上生成确定性内容，电脑上 `dart run tool/make_test_file.dart` 生成同样内容比哈希 |
| 15 | 手机日志里只想要本应用的行，但应用重启后 PID 会变 | `adb logcat --uid=<应用 uid>`（`pm list packages -U app.ferrybeam` 查 uid） |
| 16 | Windows PowerShell 5 读含中文的 `.ps1` 乱码 | 脚本存成带 BOM 的 UTF-8（`tool/android_followup.ps1`） |

### 7.2 测试钩子改为编译期开关（安全审查后）

| # | 现象 | 解决 |
|---|---|---|
| 17 | `build.gradle.kts` 里写 `java.util.Base64` 报 `Unresolved reference 'util'` | 脚本里 `java` 指向 Gradle 的 java 扩展；文件头 `import java.util.Base64` |
| 18 | `--dart-define` 传不到 Windows runner 的 C++ | Flutter 把 dart-defines（逐个 base64）写进 `windows/flutter/ephemeral/generated_config.cmake` 的 `FLUTTER_TOOL_ENVIRONMENT`；`runner/CMakeLists.txt` include 它并匹配 `base64("FB_TEST_HOOKS=true")` = `RkJfVEVTVF9IT09LUz10cnVl` |
| 19 | 带钩子和不带钩子的包共用 `build\windows\…\Debug` 与 `app-release.apk` 输出路径，容易拿错 | `tool/build_test_hooks.ps1` 构建后复制到 `build\hooks\`，脚本默认只用那里的产物 |
| 20 | PowerShell 里自定义函数 `R` / `Adb` 出怪错（`Invoke-History …`、调用深度溢出） | `r` 是 `Invoke-History` 的别名；函数名 `Adb` 与命令 `adb` 不区分大小写，函数里调 `adb` 会递归。改名或写 `adb.exe` |
| 21 | Windows debug 包里仍能搜到钩子字符串 | debug 是 JIT，`kernel_blob.bin` 含全部源码；摇树只看 release（`data/app.so`、APK 的 `libapp.so`） |
| 22 | 命令行端与图形端配对失败：`join failed code=protocol message=protocol error: operation must name its predecessor` | 命令行端二进制是核心库操作格式改变之前编的；核心库格式变了以后 `cargo build --release -p ferrybeam-cli` 重新编译再测 |
| 23 | 核心库数据库布局变了（发布前不迁移），已有的数据目录启动报 `storage` | 应用启动页提供"清除本机数据并重新开始"；测试机手动删数据目录，手机 `pm clear app.ferrybeam` 后重新 `pm grant … POST_NOTIFICATIONS` |

### 7.3 真机回归脚本的坑（2026-11-16）

| # | 现象 | 解决 |
|---|---|---|
| 24 | `android_followup.ps1 -Phases security,cli` 用 `powershell -File` 调用时只当作一个字符串 `"security,cli"`，没有阶段被执行 | 用 `powershell -Command "& '.\tool\android_followup.ps1' -Phases security,cli"` |
| 25 | 在当前 PowerShell 里直接 `& .\tool\android_followup.ps1 …` 时，adb 写到 stderr 的普通警告（`Activity not started …`）变成终止错误 | 用单独的 `powershell` 进程运行脚本 |
| 26 | 中断脚本后再跑，`Remove-Item` 报日志文件被占用 | 残留的 `adb logcat` 子进程；按命令行（含 `logcat`）结束它，不要动 adb server |
| 27 | `security` 阶段偶尔找不到 `ignoring launch options` | 手机日志环形缓冲在十几秒内就把启动日志冲掉；改为从清数据之后开始流式记录 |
| 28 | `adb install` 卡住不返回 | 手机弹出 Google Play 保护机制"要发送应用以进行安全检查吗？"，需要用户本人选择；脚本不要替用户点 |

### 7.4 Android 独立测试包 `app.ferrybeam.dev`（2026-11-16）

| # | 现象 | 解决 |
|---|---|---|
| 58 | 手机上的 `app.ferrybeam` 是在另一台电脑上构建的（签名不同），从这台电脑装任何 `app.ferrybeam` 都得先卸载、丢掉它的数据 | 带钩子的构建改为独立应用 `app.ferrybeam.dev`：`build.gradle.kts` 按 dart-defines 里的 `FB_TEST_HOOKS` 决定 `applicationId`（没有用 Gradle 风味：有了 productFlavors 以后不带 `--flavor` 的 `flutter build apk` 找不到产物，会影响 macOS 上的脚本和平常的构建）。只改 `applicationId`，Kotlin 包名和 `namespace` 仍是 `app.ferrybeam` |
| 59 | `am start -n app.ferrybeam.dev/.MainActivity` 报找不到 Activity | `.MainActivity` 按**应用 ID** 展开成 `app.ferrybeam.dev.MainActivity`，而类在 `app.ferrybeam` 包里。写全：`app.ferrybeam.dev/app.ferrybeam.MainActivity` |
| 60 | `pm list packages -U app.ferrybeam` 同时列出 `app.ferrybeam` 和 `app.ferrybeam.dev`（按子串匹配） | 脚本取 uid 时按整行 `^package:<包名> uid:` 匹配 |
| 61 | 想在 `res/` 里给 dev 包换名字和图标，同名资源放进第二个 `main` 资源目录报重复资源 | 只在带钩子时把 `src/hooks/res` 加到 `debug` / `profile` / `release` 这几个构建类型的资源目录：构建类型的资源优先于 `main`，可以覆盖同名的 `app_name`、`ic_launcher_background`、`ic_launcher_foreground` |
| 62 | 怎么从正式 APK 静态确认 `BuildConfig.FB_TEST_HOOKS=false`：R8 把 `BuildConfig` 类整个去掉了 | 看被常量折叠后留下的分支：`MainActivity` 里只有不带钩子时才会打的 `ignoring launch options` 这句，正式包的 dex 里有、dev 包里没有（`android_followup.ps1 -Phases security` 自动检查） |
| 63 | Windows 带钩子的 debug 包里 Rust 核心也是 debug 编译 | cargokit 只在 release / profile 构建时传 `--release`。要测速度时用 `build_test_hooks.ps1 -WindowsRelease` 的 release 包（实测本次 Windows ↔ Pixel 8 的速度两者差别不大，瓶颈不在电脑上，见 app.md） |
| 64 | 新路径的 exe 第一次监听会弹防火墙框 | 测速时用已经有放行规则的路径（例如 `build\windows\x64\runner\Release\ferrybeam.exe`，就是 `-WindowsRelease` 复制前的同一个文件）；没有放行时手机发起的局域网连接进不来，可能走中转 |

## 8. macOS（2026-11-16）

版本：macOS 15.6（Apple Silicon）、Xcode 26.3、Flutter 3.50.0、CocoaPods 1.17、Rust 1.100（rustup）。
Flutter 3.50 在 macOS 上混用 Swift Package Manager（四个插件）和 CocoaPods（`ferrybeam_bridge`，cargokit 只提供 podspec），
构建时会提示 `ferrybeam_bridge` 不支持 SPM，"将来会变成错误"——目前只是警告。

| # | 现象 | 原因 | 解决 |
|---|---|---|---|
| 29 | `No signing certificate "Mac Development" found … matching team ID "A7K52JC47D"` | 证书名 "Apple Development: Xiao Gong (A7K52JC47D)" 括号里是个人 ID，团队 ID 是证书的 OU 字段 `365SB2575S`（`security find-certificate -c … -p \| openssl x509 -noout -subject`） | `DEVELOPMENT_TEAM = 365SB2575S`，`CODE_SIGN_IDENTITY = "Apple Development"`，手动签名、无描述文件 |
| 30 | cargokit 编译它的构建工具时卡住约 12 分钟后失败：`gen_kernel_aot.dart.snapshot … library load disallowed by system policy` | Flutter SDK 的文件带 `com.apple.quarantine`，macOS 拒绝加载这个 dylib 形式的快照；cargokit 每次全新构建都要 `dart compile kernel` | 用户本人去掉了 SDK（真实位置 `/opt/homebrew/share/flutter`）上的隔离属性。新开发机装完 Flutter 后先检查 `xattr …/dart-sdk/bin/snapshots/gen_kernel_aot.dart.snapshot` |
| 31 | 链接 `ferrybeam_bridge.framework` 失败：`_SCDynamicStoreCreateWithOptions`、`_SCNetworkInterfaceCopyAll` … 找不到 | Rust 静态库依赖的系统框架（`cargo rustc --lib --crate-type staticlib -- --print native-static-libs`）cargokit 的 podspec 没声明 | `macos/Podfile` 的 `post_install` 给这个 pod 加 `-framework SystemConfiguration/Security/CoreFoundation/Foundation -liconv`；`pod install` 每次由 Flutter 自动跑，改 Podfile 即生效 |
| 32 | Release 包的 entitlements 里出现 `com.apple.security.get-task-allow = true` | 用开发证书签名时 Xcode 默认注入 | Release / Profile 设 `CODE_SIGN_INJECT_BASE_ENTITLEMENTS = NO`；`codesign -d --entitlements -` 检查 |
| 33 | 钥匙串返回 `-34018 A required entitlement isn't present` | 数据保护钥匙串（`kSecUseDataProtectionKeychain`）要求访问组被描述文件授权；只有开发证书、没有描述文件时 app group 也不行 | 改用登录钥匙串 + 访问列表检查（`docs/app.md` 9.2）。以后有 Developer ID 描述文件时可以改回，需要迁移 |
| 34 | 启动即崩：`-[FerryBeam.AppDelegate applicationDidFinishLaunching:]: unrecognized selector` | 模板外加了 `super.applicationDidFinishLaunching(...)`，`FlutterAppDelegate` 没有实现它 | 不调 super |
| 35 | 窗口隐藏启动（`--minimized`、第二个实例）时 Dart 根本不运行，节点不启动 | `FlutterViewController(project:)` 自己创建的引擎要等视图显示才运行 | 先 `FlutterEngine(name:project:)` + `run(withEntrypoint:)`，再 `FlutterViewController(engine:…)` |
| 36 | 第二个实例交接后不退出 | `NSApp.terminate` 要等 Flutter 的退出握手 | 这时什么都没启动，直接 `exit(0)` |
| 37 | release 构建编了 x86_64，并自动执行了 `rustup target add x86_64-apple-darwin` | Flutter 的 macOS release 是通用二进制（arm64 + x86_64），cargokit 按 `ARCHS` 编 | 接受（Intel Mac 也能用）。这是对工具链的改动，特此说明 |
| 38 | flutter_rust_bridge 默认加载器在 macOS 上也先找当前目录和环境变量指定的目录 | 同 Windows（`docs/app.md` 第 3 节） | `_bridgeLibrary()` 用包内绝对路径 |
| 39 | `screencapture -l <窗口号>` 报 `could not create image from window` | 终端没有"屏幕录制"权限（不去改） | 用带钩子的 `--shot` / `--shot-dir`（应用自己渲染，不截屏） |
| 40 | zsh 里 `log show …` 报 `too many arguments` | `log` 是 zsh 内建命令 | 用 `/usr/bin/log show --predicate 'processID == <pid>'` |
| 41 | 端到端时系统通知中心出现"FerryBeam 想要发送通知"请求 | 实例在后台收到配对请求，第一次发通知时请求权限（设计如此） | 不影响传输；没人点就一直未决定，通知不显示 |
| 42 | 测试程序在自建钥匙串里新建的项，读回时没有分区信息 | `SecKeychainCreate` / `security create-keychain` 建的都是旧格式（v256），项没有 `partition_id`；登录钥匙串是 v512 | 分区相关的正常路径只能在登录钥匙串里验证（用 `dev` 风味自己的项）；临时钥匙串用来验证各种"拒绝" |
| 43 | `SecTrustedApplicationCopyRequirement`、`SecTrustedApplicationValidateWithPath` 编译时找不到 | Security.framework 导出它们（SDK 的 `Security.tbd` 里有），但公开头文件没有声明 | `dlsym` 取 `SecTrustedApplicationCopyRequirement`；取不到时拒绝使用钥匙串项 |
| 44 | 想让带钩子的包用不同的 Bundle ID，但 Xcode 拿不到 `--dart-define` 的值 | `DART_DEFINES` 里除了我们的还有 Flutter 自己加的一串，xcconfig 无法据此分支 | 用 Flutter 风味：`flutter build macos --flavor dev` 对应方案 `dev` 和配置 `Release-dev`；配置用 xcodeproj gem 从原配置复制，Podfile 的 `project` 映射里加上 `-dev` 配置；Dart 用 `appFlavor` 核对 |

## 9. iOS（2026-11-16，分支 `ios`）

版本：Xcode 26.3（iOS SDK 26.2）、Flutter 3.50.0、CocoaPods 1.17、Rust 1.100；真机 iPhone 16，iOS 27.2.1。
Flutter 3.50 的 iOS 模板用 UIScene（`SceneDelegate`）和"隐式引擎"（`FlutterImplicitEngineDelegate`），插件走 SPM，
只有 `ferrybeam_bridge`（cargokit 的 podspec）走 CocoaPods，构建时提示它不支持 SPM——目前只是警告。

| # | 现象 | 原因 | 解决 |
|---|---|---|---|
| 45 | `netdev-0.46.3 … cannot find type in6_ifreq in crate libc`；修掉它之后 `netwatch-0.19.3` 又报找不到 `RTM_*`、`RTAX_*` | libc 0.2.190 起这些声明只对 `target_os = "macos"` 存在（0.2.189 及以前对所有苹果平台都有）。社区已知问题：netdev 的修复 shellrow/netdev#192、#195 还没发版，netdev 0.47.0 代码相同；netwatch 主线也还在用这些常量 | **锁定**：`app/rust/Cargo.toml` 加显式依赖 `libc = "=0.2.189"`（注释写明原因）。mio 1.2.5 要求 libc ≥ 0.2.190，解析器因此自动停在 mio 1.2.4，不需要另写。`cargo update --dry-run --verbose` 实测显示 `Unchanged libc v0.2.189 (available: v0.2.191)`、`Unchanged mio v1.2.4 (available: v1.2.5)`，不会被冲掉。最初是用 `cargo update -p mio --precise 1.2.4`、`cargo update -p libc --precise 0.2.189` 改的 lockfile；第一步顺带把三个包的 `windows-sys` 从 0.61 换成 0.52，手工改回，最终 lockfile 只有 libc、mio 两个版本变化，外加桥接层自己多了一条 libc 依赖。**解除条件**：netdev 和 netwatch 发布了修复版本、iroh 跟进之后，删掉这一行、`cargo update`，再编 `aarch64-apple-ios` 确认。锁定后 macOS（`cargo clippy --all-targets`）、Android（`cargo ndk -t arm64-v8a check --locked`）、iOS（`cargo build --target aarch64-apple-ios --locked`）都通过 |
| 46 | iOS 的 Rust 静态库要哪些系统库 | 同 #31 | `cargo rustc --target aarch64-apple-ios --lib --crate-type staticlib -- --print native-static-libs`：比 macOS 多 `-framework Network`。写在 `ios/Podfile` 的 `post_install` |
| 47 | `Provisioning profile "iOS Team Provisioning Profile: *" is Xcode managed, but signing settings require a manually managed profile` | 通配描述文件是 Xcode 管理的，不能配手动签名 | 自动签名（`CODE_SIGN_STYLE = Automatic`，团队 365SB2575S），Xcode 自己选中这份通配描述文件，不需要联网改账号 |
| 48 | 想去掉正式包的 `get-task-allow`：加 entitlements 文件写 `false` 后报 `Provisioning profile … doesn't match the entitlements file's value for the get-task-allow entitlement`，同时报 `PLA Update available` | 开发描述文件下 Xcode 坚持 `get-task-allow = true`；PLA 是开发者账号有新版协议没同意 | 不处理：开发证书签的 iOS 包本来就是给开发设备用的，分发描述文件签的包不带它。PLA 需要账号持有人登录 developer.apple.com 同意，以后建显式 App ID / 推送 / 分发描述文件之前必须先做 |
| 49 | 带钩子的包用不同 Bundle ID | 同 #44 | 同 macOS：方案 `dev`、配置 `Debug-dev / Release-dev / Profile-dev`（xcodeproj gem 从原配置复制），`Flutter/Debug-dev.xcconfig`、`Release-dev.xcconfig` 引用 CocoaPods 生成的 `-dev` 配置；`-dev` 配置另设 Swift 编译条件 `FB_DEV_FLAVOR` |
| 50 | Flutter 在 iOS 上不把进程参数交给 Dart 的 `main(args)`；`FlutterDartProject.dartEntrypointArguments` 在 iOS 上标着 `API_UNAVAILABLE(ios)` | 引擎设计如此 | `PhoneIntegration.swift` 的 `launchArgs`（只在 `FB_DEV_FLAVOR` 下编进去）读 `ProcessInfo.processInfo.arguments` 经通道交给 Dart。`xcrun devicectl device process launch … app.ferrybeam.dev -- ARGS` 会把 `--` 本身也传进来，Swift 去掉它 |
| 51 | 带 `--data-dir=Library/x` 启动后节点报 `file error: Operation not permitted` | iOS 应用进程的工作目录是 `/`，相对路径落到根目录；Dart 的 `Platform.environment['HOME']` 在 iOS 上为空 | Swift 一并返回 `NSHomeDirectory()`，Dart（`iosTestPaths`）把路径型参数的相对路径解析到数据容器下 |
| 52 | `devicectl device process launch --console` 看不到任何 Flutter 输出；测试工程师复现 2/2：带 `--console` 启动 dev 包约 1 秒后应用被 SIGKILL（`App terminated due to signal 9`），不带就正常 | release 构建的 Flutter 日志进 os_log，不进 stdout；被杀的原因没查 | **不要用 `--console`**。以 `--test-log` 文件为准；要看系统日志用 Flutter 自带的 `bin/cache/artifacts/libimobiledevice/idevicesyslog -u <UDID> -p Runner`，`DYLD_LIBRARY_PATH` 指向同目录下 libimobiledevice、libimobiledeviceglue、libplist、libusbmuxd、openssl。idevicesyslog 不会自己结束：放后台、固定秒数后 kill，不要等它退出 |
| 53 | 用 `devicectl device copy to` 推进去的文件放在它新建的目录里，节点在这个目录里写文件报 `Permission denied (os error 13)` | devicectl 新建的目录应用写不进去 | 推文件只放进应用自己建过的目录（先让应用用 `--test-log=Documents/fbtest/x.log` 之类建出目录）；覆盖已有文件可以 |
| 54 | iPhone 与 Mac 实例配对后全程走中转（约 23–45 KiB/s） | 不是权限问题（老板已对 dev 包点了"允许本地网络"）。iPhone 配对码里的地址是 `192.168.243.24`（Wi-Fi）、`10.5.12.44`、`10.41.126.225`、`10.60.200.26`、`192.0.0.6`（蜂窝）和公网 `118.201.124.124`；Mac 是 `10.22.113.203`（公司内网，对称型 NAT）。两边不在同一网段，打洞也打不通，走中转是预期的 | 同一 Wi-Fi 下的直连要在两台设备真的同网段时再测 |
| 56 | 覆盖安装后应用的数据容器路径变了（`…/Application/5D296BC6-…` → `…/7B010042-…`），数据原样保留 | iOS 的设计 | 不能在数据库里存容器内的绝对路径；见 `docs/ios.md`"应用更新后数据容器路径会变" |
| 57 | `devicectl device process launch --terminate-existing` 在要结束别人留下的实例时卡住（60 秒超时），不带这个参数立即成功；之后应用进程在，但 Mac 来配对时连不上它 | 前者原因没查；后者怀疑应用被挂在后台（手机停在锁屏界面，背光仍亮） | 先用 `info processes` 找到 PID，`process terminate --pid … --kill`，再不带 `--terminate-existing` 启动；测试时保证手机已解锁、应用在前台 |
| 55 | 第一次启动刚装好的正式包 `app.ferrybeam`（带测试参数）时 `devicectl device process launch` 超过 5 分钟不返回，手机上没有进程、容器里没建任何目录；10 分钟后不带参数重试立即成功，随后带参数启动也正常 | 没查清。不是参数导致（之后带同样参数启动正常）；当时设备显示已解锁（`lockState`：`unlockedSinceBoot: true`）。老板反馈应用是在重试那次才真正在手机上打开，并弹出了"本地网络"框 | 所有 `devicectl` 调用都带超时（放后台，固定秒数后 kill，再查 `info processes`），超时后重试一次；仍不行再找人看手机屏幕 |

## 10. Windows：回到 Windows 开发机验证内部存储（2026-11-16，分支 `windows-verify`）

| # | 现象 | 原因 | 解决 |
|---|---|---|---|
| 58 | 在独立工作树里 `flutter pub get` 报 `Building with plugins requires symlink support` | 新工作树没有插件目录联接 | 先 `pub get` 一次（会失败但生成 `.flutter-plugins-dependencies`），再 `tool\link_windows_plugins.ps1`，再 `pub get` |
| 59 | `outbox_test` 和 `app_controller_test` 的 outbox 清理在 Windows 上失败 | `Directory.list` 在 Windows 上用 `\` 拼子路径，和用 `/` 拼的 `<root>/<名字>` 比较永远不等 | 按文件夹名比较（`lib/state/outbox.dart`） |
| 60 | 核心库 `storage::handed_over_files_are_kept_until_every_member_has_them` 在 Windows 上两次都失败（`NotFound("file item …")`） | 测试在条目同步到 B 之前就让 B 下载 | 先 `wait_file(.., Remote)` 再下载（只改测试） |
| 61 | 点开没有关联程序的文件，界面卡住约 25 秒，然后什么也没发生 | Windows 11 上 `ShellExecuteEx` 即使带 `SEE_MASK_FLAG_NO_UI` 也**成功返回**并启动 `OpenWith.exe`（"你要如何打开这个文件"），而不是报 `ERROR_NO_ASSOCIATION`；加上 `SEE_MASK_NOASYNC` 和所属窗口后会挂住 UI 线程 | 先 `AssocQueryString(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_PROGID)` 判断有没有默认程序（经典程序和商店应用都有 ProgID；`ASSOCSTR_COMMAND` 对商店应用会失败，不能用） |
| 62 | 给文件写 `Zone.Identifier` 后文件的修改时间变了 | NTFS 写任何数据流都更新文件的修改时间（实测） | 核心库在记录修改时间之前写；应用层不给内部文件补写（否则核心库认为本机这份被改过） |
| 63 | `AssocIsDangerous` 对 `.msix .appx .jar .py .rdp .themepack .diagcab .xll` 等返回 FALSE | 系统内置清单较旧 | 系统接口加自己的名单（`windows/runner/file_safety.cpp`） |
| 64 | `vcvars64.bat` 输出 `'vswhere.exe' is not recognized` | 它内部按 PATH 找 vswhere | 无害，`2>nul` 屏蔽；脚本自己用 `%ProgramFiles(x86)%\Microsoft Visual Studio\Installer\vswhere.exe` 定位 |
| 65 | PowerShell 里 `Wait-Until { $part = …; … }` 之后 `$part` 是空的 | 脚本块在被调用的函数作用域里执行，赋值不会带出来 | 等待结束后重新取一次（`e2e_windows.ps1`） |
| 66 | PowerShell 命令里写含 `’`（U+2019）的字符串时报解析错误 | Windows PowerShell 5.1 把 `’` 当作单引号 | 改含弯引号的文件用编辑工具，不在命令行里拼 |
| 67 | iOS 签名构建报 `Entitlements file "NotificationService.entitlements" was modified during the build`，删 `app/build/ios` 也没用（Xcode 3 秒就"构建完成"） | 切分支 / 合并重写了授权文件，Xcode 在 `~/Library/Developer/Xcode/DerivedData/Runner-*` 里的旧构建记录与之对不上（2026-11-20，Mac） | `xcodebuild -workspace ios/Runner.xcworkspace -scheme Runner -configuration Release clean` 后重编；不要设 `CODE_SIGN_ALLOW_ENTITLEMENTS_MODIFICATION` |
