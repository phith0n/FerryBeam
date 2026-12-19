# FerryBeam

在同一个人的多台设备之间共享文字和文件的软件，自动选择可用的连接方式（局域网、打洞直连、限速中转）。
计划公开发布，暂不考虑中国市场。仓库目录名仍是早期的 `anysend`，项目名是 FerryBeam，应用 ID 是 `app.ferrybeam`。

与用户用中文交流。用户是公司老板，让 Claude 以研发主管身份带 agent 团队开发；用户不要求懂实现细节，
汇报时先说结论，术语要解释。

## 从哪里读起

| 文档 | 内容 |
|---|---|
| `docs/design.md` | 第一期规格。**第 13 节是为账号与订阅预留的架构约束，新设计必须对照。** 第 3–6 节关于成员模型和文件传输的细节已被实现超越，以 `core-api.md` 为准 |
| `docs/core-api.md` | 核心库 `Node` 门面的完整说明。第 13 节是成员模型（规则集 Ω）及其保证与不保证；末尾有与规格的差异和当前状态 |
| `docs/server.md` | 服务端接口、鉴权、配置、部署要点、已知风险 |
| `docs/cli.md` | 命令行端命令参考和 JSON 输出 |
| `docs/app.md` | Flutter 应用的结构、平台集成入口、启动参数、测试脚本、交接清单、给用户的手工检查清单 |
| `docs/app-toolchain.md` | 构建工具链踩过的坑（NDK、cargokit、TLS 后端、Android 网络变化、符号链接等）。做新平台前先读 |
| `deploy/README.md` | 从全新云主机开始的部署步骤 |

## 结构

```
crates/ferrybeam-core     核心库：身份、设备圈成员模型、日志同步、文件传输、连接策略、服务端对接、存储（SQLite）
crates/ferrybeam-cli      命令行端 ferrybeam；smoke/smoke.py 是端到端冒烟脚本
crates/ferrybeam-api      服务端 HTTP 接口类型、请求签名、异步客户端（不依赖 iroh）
crates/ferrybeam-server   服务端：设备登记、文字信箱、推送、唤醒、给中转做准入回调（axum + SQLite）
app/                      Flutter 应用（Windows、Android）。app/rust 是 flutter_rust_bridge 桥接层，不属于根工作区
deploy/                   Dockerfile、docker-compose（iroh-relay + ferrybeam-server + 按域名分流的前置代理）
scripts/env.ps1, env.sh   这台 Windows 开发机的工具链环境（其他机器需要另配）
```

技术栈：Rust + iroh 1.4（按设备公钥拨号的 QUIC，自动打洞与中转回落）；Flutter + flutter_rust_bridge 2.x；
中转直接用官方 `iroh-relay`。不要凭记忆写 iroh 代码，1.0 之后接口变化很大，以 docs.rs 和 cargo registry 里的源码为准。

## 用户已确认的决策和原则

- 第一期做 Windows、Android、命令行端和服务端。iOS 排在其后（用户有苹果开发者账号，Mac 在办公室）。不用 Electron。
- **服务端只做轻量中介**：官方中转限速兜底，离线信箱只存文字密文，不存文件。任何会让官方服务器承担文件流量或存储的方案都要先和用户确认。
- **把用户当作完全不懂计算机的人**：任何地方都有一个默认，默认即最优，由应用自己选最合适的方式传输；不给用户选择的压力，
  首次启动不加任何选择；"中转""直连""离线""票据"这类词不出现在主界面，技术选项收进"高级设置"。命令行端面向懂技术的用户，可保留术语。
- **商业模式方向**：免费的官方中转限制速度（服务器执行）和文件大小（应用执行，初始 100 MB）；以后可出付费订阅解除限制。
  现在不实现账号和订阅，但架构要留余地，见 `docs/design.md` 第 13 节。
- **成员模型的取舍**：被移除的设备绝对回不来、看不到新内容，优先于"攻击者不能迫使用户重新配对"。
  代价是任何曾在圈内的设备（密钥泄露且客户端被改造）可以把整个圈解散。这是 Claude 提出、用户未反对的取舍。
- git：每个阶段完成并经核对后做本地提交。**用户只授权了本地提交，没有授权 push。**

## 工作方式

- 主管（主会话）负责分工、独立复跑测试核对结果、提交。不要只转述 agent 的报告；报告里的测试结果要自己复跑确认，
  没复跑的在汇报和提交说明里标明"工程师报告"。
- 模型分配：需要判断力的设计工作（例如成员模型）用 Fable；范围明确的执行工作用 Opus 5.5；
  **安全审查、漏洞复验、写复现程序一律用 Opus 5.5**（Fable 的安全防护会误拦这类工作）。用户说过不必为省额度牺牲质量。
- 各模块有归属，agent 只改自己归属的目录；并行时给每个 agent 独立的 `CARGO_TARGET_DIR`，避免互相等文件锁。
- 修复和它的测试不能由同一个人说了算：安全相关的改动要由没参与实现的审查者独立复验。
- 测试钩子和调试启动参数由编译期开关 `FB_TEST_HOOKS` 控制，默认关闭；自动化脚本用 `app/tool/build_test_hooks.ps1` 构建带钩子的产物。
  面向用户的构建里不得有任何可被外部触发的调试入口。

## 常用命令（Windows 开发机；每条命令前先加载环境）

```
. D:\pro\anysend\scripts\env.ps1            # PowerShell；bash 用 source /d/pro/anysend/scripts/env.sh

cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo clippy --all-targets -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo ndk -t arm64-v8a check -p ferrybeam-core                        # Android 交叉检查
python crates/ferrybeam-cli/smoke/smoke.py --bin <ferrybeam 可执行文件>   # 命令行冒烟，8 个场景

cd app
flutter analyze; flutter test
powershell -File tool\build_test_hooks.ps1        # 带钩子的 Windows 包和 APK，输出到 build\hooks\
powershell -File tool\e2e_windows.ps1             # Windows 双实例端到端，含 1 GB 强杀续传；-Policy offline 测纯局域网
powershell -File tool\e2e_cli_gui.ps1             # 命令行端与图形端互传
powershell -File tool\android_followup.ps1        # 真机全流程（需要手机解锁并与电脑在同一 Wi-Fi）
```

Windows 开发机：工具链在 `D:\program\` 下（Flutter、Android SDK、adb）；测试手机是 Pixel 8（Android 17），
adb 序列号 `41130DLJH001A7`，只操作 `app.ferrybeam`，不改手机系统设置。本机未开 Windows 开发者模式，
插件变化后要重跑 `app/tool/link_windows_plugins.ps1`。

## 当前状态（2026-11-16，请随进展更新这一节）

已完成并提交：四个 Rust crate 的功能；应用接入核心库；Windows 与 Pixel 8 的真机验收（配对、双向文字、
双向大文件与强杀续传、纯局域网、命令行端互传，全部通过）；容器部署在本机实测；两轮安全审查的修复
（应用的调试入口与分享入口、发送方执行中转策略、文件内容哈希、磁盘与缓存上限等）。

进行中 / 未完成：

1. **成员模型（规则集 Ω）还不能发布。** 第三次复验确认规则本身成立，但实现有两处必须修：
   成员操作"尾部"截断到 2048 条会让诚实的移除传不到某些设备；"待定"身份树使存储和求值无界增长且无法清除。
   另有若干中低危项。第二位审查者的独立审查尚未交付。修复后需再次独立复验。
2. **界面去术语改造进行中**：设置页改为"自动（推荐）"加折叠的高级设置；状态用词改为已连接 / 速度较慢 / 未连接；
   大文件不再弹窗询问，超过官方中转大小上限的提示用户换网络；错误提示全部本地化。
3. 待做：官方中转地址和文件大小上限改为由服务端登记响应下发（`design.md` 第 13 节的要求，现在是构建参数）；
   请求签名绑定服务器主机名（已评估，约一人日，建议上线前做）；`remove_member` 增加"连同它拉进来的设备一起移除"的选项。
4. 未验证：真实 FCM 推送（没有 Firebase 项目）；真实域名下的证书签发与线上限速效果（没有云主机）；
   扫码、拖放、托盘菜单、从相册分享等需要人手操作的入口（清单在 `docs/app.md`）；手机休眠 / Wi-Fi 省电下连接路径是否稳定；
   真实中转路径上的文件传输。
5. 用户需要提供才能继续的资源：有公网 IP 的云主机和两个域名（部署中转与服务端）、Firebase 项目。
   默认中转目前是 iroh 的公共中转（限速、仅适合开发测试），发布前必须换成自己的。

## iOS（尚未开始）

同一个 Flutter 工程加 iOS 平台即可，核心库、界面、桥接层直接复用；需要用 Swift 重写平台集成（Android 侧是
`app/android/.../kotlin/app/ferrybeam/` 下的那些）。动手前先确认的事项：

- 局域网发现：iOS 上应用自己收发组播需要向苹果申请权限，应改用系统的 Bonjour 接口（只需"本地网络"权限）。
  先查清核心库现在用的 mDNS 实现发出的是不是 Bonjour 能识别的标准 DNS-SD 格式，否则其他平台也要改。
- 没有前台服务：大文件基本只能在应用处于前台时传输。
- 后台收文字需要 APNs 和通知服务扩展（扩展里要能调用核心库的信封解密，内存限制很严）；服务端目前只有 FCM 发送器。
- 系统分享菜单是独立的扩展程序。
- 私钥用钥匙串保护；网络变化时调用 `network_changed()`；"本地网络"权限弹窗出现前要先向用户说明原因。
- 建议顺序：先做到前台配对、收发文字和文件，再做后台推送和分享扩展。
