# 开发环境

项目需要的工具：Rust（stable）、Flutter（stable）、Python 3（命令行冒烟脚本）、protoc；
做 Android 需要 Android SDK / NDK、JDK 和 `cargo-ndk`；做 Windows 桌面需要 Visual Studio 的 C++ 构建工具；
做 iOS / macOS 需要 Xcode 和 CocoaPods；验证容器部署需要 Docker。

`CLAUDE.md` 里的常用命令假定这些工具已经在 PATH 里。下面按机器记录它们的位置和加载方式；
换新机器时在这里加一节。

## Windows 开发机（主力机，Windows 11）

工具链没有加进系统 PATH，每条命令前先加载环境：

- PowerShell：`. D:\pro\anysend\scripts\env.ps1`
- Git Bash：`source /d/pro/anysend/scripts/env.sh`

这两个脚本里的路径是这台机器专用的：

| 工具 | 位置 |
|---|---|
| Rust | `%USERPROFILE%\.cargo\bin`（stable，msvc，已加 Android 的三个 target） |
| Flutter | `D:\program\flutter` |
| Android SDK | `D:\program\android-sdk`（NDK 28.2；`platform-tools` 是指向下面 adb 的目录联接） |
| adb | `D:\program\adb\platform-tools` |
| JDK 21 | `C:\Program Files\Zulu\zulu-21` |
| protoc | `D:\program\protobuf\bin` |
| Visual Studio 2022 Build Tools | 默认位置（C++ 工作负载） |

注意事项：

- 没有开启 Windows 开发者模式，Flutter 建不了插件的符号链接；插件有增减后重跑
  `app/tool/link_windows_plugins.ps1`。
- 防火墙：2026-11-17 起已用 `scripts/dev-firewall.ps1 -Apply`（管理员）关掉了"新程序被阻止时通知"，
  不再弹窗；没有规则的程序被静默阻止局域网入站（回环地址不受影响）。脚本里列出的几个目录
  （`D:\pro\FerryBeam`、`D:\pro\anysend`、`D:\pro\fb-win`、`D:\pro\fb-android`）里的 Windows 图形端与命令行端按固定路径放行，
  只放行本地子网。新增工作树或可执行文件位置时要改脚本里的列表并重新运行。恢复用 `-Revert`。
  2026-11-19 列表加了仓库现在的路径 `D:\pro\FerryBeam` 和带钩子的 Windows 正式构建 `app\build\hooks\windows-release\ferrybeam.exe`
  （dd99683、abde940）；**改完后还没有用管理员重新运行过 `-Apply`**，在那之前只走局域网的测试从仓库路径跑会失败
  （真机脚本的 offline 阶段因此失败过）。
- 多个 agent 并行编译时各用独立的 `CARGO_TARGET_DIR`（例如 `target-coreint`、`target-fix`），
  这些目录已在 `.gitignore` 里。

测试手机：Pixel 8，Android 17，arm64，有 Google 服务，USB 连接，adb 序列号 `41130DLJH001A7`。
这是用户本人的手机：自动化脚本只安装和操作测试包 `app.ferrybeam.dev`（带测试钩子的独立包，与机主日常用的 `app.ferrybeam` 并存，见 `docs/app.md`），
不改系统设置，不尝试解锁，截图只在 FerryBeam 处于前台时进行。
手机需要与电脑在同一个 Wi-Fi 下才能测局域网直连。

## macOS 开发机（Apple Silicon，macOS 15.7）

每条命令前先加载环境：`source scripts/env-macos.sh`（加载 cargo、JDK 21、Android SDK/NDK）。

| 工具 | 安装方式与位置 |
|---|---|
| Rust 1.100（stable） | 官方脚本安装的 rustup，`~/.cargo`、`~/.rustup`；已加 Android 的四个 target |
| cargo-ndk 4.1.2、flutter_rust_bridge_codegen 2.13.0 | `cargo install`（codegen 用 `--version 2.13.0 --locked`） |
| Flutter 3.50（stable，含 Dart） | `brew install --cask flutter`，位于 `/opt/homebrew/share/flutter` |
| CocoaPods 1.17、protoc | `brew install cocoapods protobuf` |
| Xcode 26.3 | App Store |
| JDK 21 | Zulu 21，`/usr/libexec/java_home -v 21`（系统默认 java 是 17，所以脚本里显式设 `JAVA_HOME`） |
| Android SDK | `brew install --cask android-commandlinetools`，SDK 根目录 `/opt/homebrew/share/android-commandlinetools`；用其中的 `sdkmanager` 装了 `platforms;android-36`、`build-tools;36.1.0`、`ndk;28.2.13676358`、`platform-tools` |
| Docker、Python 3 | 已有 |

注意事项：

- brew 另装过一份 adb（`/opt/homebrew/bin/adb`），`flutter doctor` 会提示有多份 adb。环境脚本把 SDK 里的 adb 放在 PATH 前面。
- 代码签名用钥匙串里的 "Apple Development" 证书（团队 ID 在 Xcode 工程里）。证书和私钥只在钥匙串里，不进仓库。
  用固定证书签名后，macOS 防火墙、本地网络权限、钥匙串授权在重新编译后仍然有效；没签名的程序每次编译都会重新询问。
- macOS 防火墙开启时，每个新编译的、会监听端口的测试程序都会弹出"是否接受传入连接"。开发期间防火墙已由用户关闭
  （`socketfilterfw --setglobalstate off`，需要管理员密码；恢复用 `on`）。
- Flutter 由 brew 安装后带着 macOS 的下载隔离标记，cargokit 编译构建工具时会被系统拦下（弹"无法验证"框或卡住）。
  用户同意后已执行 `xattr -dr com.apple.quarantine /opt/homebrew/share/flutter`；升级 Flutter 后可能要再做一次。
- 用自动化操作界面时（操作界面要"辅助功能"权限，看 Mac 窗口要"屏幕录制"权限）：Mac 窗口被遮挡时不重绘，截图前先把 FerryBeam 提到最前；
  `pbcopy`、`xcrun simctl pbcopy` 要设 `LANG=en_US.UTF-8`，否则中文乱码；模拟器默认是拼音输入法，直接打字会被组字，用剪贴板粘贴更可靠
  （模拟器里配对用"复制配对码 + `simctl pbcopy/pbpaste`"）。模拟器只能跑调试版。
- 测试手机（Pixel 8）与 Windows 开发机是同一台，规矩相同。这台 Mac 在公司内网、手机在访客 Wi-Fi 时两者不在同一局域网，
  只能测经互联网的路径；同一局域网下的直连要两台设备在同一网络时再测。
