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
- 新编译出的、会监听网络的程序首次运行时会弹出 Windows 防火墙提示。不点也不影响只用回环地址的测试；
  Windows 图形端和命令行端的放行规则按路径记录，重新编译后仍然有效。
- 多个 agent 并行编译时各用独立的 `CARGO_TARGET_DIR`（例如 `target-coreint`、`target-fix`），
  这些目录已在 `.gitignore` 里。

测试手机：Pixel 8，Android 17，arm64，有 Google 服务，USB 连接，adb 序列号 `41130DLJH001A7`。
这是用户本人的手机：只安装和操作 `app.ferrybeam`，不改系统设置，不尝试解锁，截图只在 FerryBeam 处于前台时进行。
手机需要与电脑在同一个 Wi-Fi 下才能测局域网直连。

## macOS 开发机

尚未配置。配置后在这里记录工具的安装方式、iOS 测试设备和签名配置的位置（不要把证书或密钥写进仓库）。
