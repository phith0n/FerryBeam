# FerryBeam

在同一个人的多台设备之间共享文字和文件的软件，自动选择可用的连接方式（局域网、打洞直连、限速中转）。
计划公开发布，暂不考虑中国市场。仓库目录名可能仍是早期的 `anysend`，项目名是 FerryBeam，应用 ID 是 `app.ferrybeam`。

与用户用中文交流。用户是公司老板，让 Claude 以研发主管身份带 agent 团队开发；汇报时先说结论，术语要解释。

## 文档导航

| 文档 | 内容 |
|---|---|
| `docs/status.md` | **当前进度**：已完成、进行中、待做、未验证的事项，以及需要用户提供的资源。开始工作前先读，阶段完成后更新 |
| `docs/backlog.md` | 待办池：候选的缺陷修复和新功能，不一定都做，由机主挑 |
| `docs/design.md` | 第一期规格。第 13 节是为账号与订阅预留的架构约束，新设计必须对照。第 3–6 节里成员模型和文件传输的细节已被实现超越，以 `core-api.md` 为准 |
| `docs/core-api.md` | 核心库 `Node` 门面的完整说明；第 13 节是成员模型（规则、保证与明确不保证的） |
| `docs/roster-design.md` | **成员模型第二版（设备名单）设计草案**，待机主确认；确认后取代 `core-api.md` 第 13 节等处的成员规则 |
| `docs/p2p-design.md` | 点对点消息模型的设计：消息只发给指定设备，账本只留成员变更；决策与理由，第 18 节是独立安全审查的结论与处理。接口细节以 `core-api.md` 为准 |
| `docs/ble-design.md` | 蓝牙连接（BLE）的设计：空中协议、链路上认人的握手、核心库与各平台原生层之间的契约（改契约先改这里）；第 7 节是真机验证范围和已知问题 |
| `docs/server.md` | 服务端接口、鉴权、配置、部署要点、已知风险 |
| `docs/cli.md` | 命令行端命令参考和 JSON 输出 |
| `docs/app.md` | Flutter 应用的结构、平台集成入口、启动参数、测试脚本、给用户的手工检查清单 |
| `docs/app-toolchain.md` | 构建工具链踩过的坑。做新平台前先读 |
| `docs/ios.md` | iOS 端的计划与开工前要确认的事项 |
| `docs/dev-environment.md` | 各台开发机的工具链位置、测试设备、环境加载方式 |
| `deploy/README.md` | 从全新云主机开始的部署步骤 |

## 结构

```
crates/ferrybeam-core     核心库：身份、设备圈成员模型、日志同步、文件传输、连接策略、服务端对接、存储（SQLite）
crates/ferrybeam-cli      命令行端 ferrybeam；smoke/smoke.py 是端到端冒烟脚本
crates/ferrybeam-api      服务端 HTTP 接口类型、请求签名、异步客户端（不依赖 iroh）
crates/ferrybeam-server   服务端：设备登记、文字信箱、推送、唤醒、给中转做准入回调（axum + SQLite）
app/                      Flutter 应用。app/rust 是 flutter_rust_bridge 桥接层，不属于根工作区
deploy/                   Dockerfile、docker-compose（iroh-relay + ferrybeam-server + 按域名分流的前置代理）
scripts/                  开发机的环境加载脚本（见 docs/dev-environment.md）
```

技术栈：Rust + iroh 1.4（按设备公钥拨号的 QUIC，自动打洞与中转回落）；Flutter + flutter_rust_bridge 2.x；
中转直接用官方 `iroh-relay`。

各部分怎么配合：界面只调用核心库的 `Node` 门面，不接触网络和数据库；核心库在所有平台和命令行端共用；
官方服务由两个程序组成——中转（转发密文）和服务端（登记、信箱、推送、中转准入），应用没有它们也能在局域网内工作。

## 产品原则与已确认的决策

- **服务端只做轻量中介**：官方中转限速兜底，离线信箱只存文字密文，不存文件。任何会让官方服务器承担文件流量或存储的方案都要先和用户确认。
- **把用户当作完全不懂计算机的人**：任何地方都有一个默认，默认即最优，由应用自己选最合适的方式传输；不给用户选择的压力，
  首次启动不加任何选择；"中转""直连""离线""票据"这类词不出现在主界面，技术选项收进"高级设置"。
  命令行端面向懂技术的用户，可保留术语。
- **商业模式方向**：免费的官方中转限制速度（服务器执行）和文件大小（应用执行）；以后可出付费订阅解除限制。
  现在不实现账号和订阅，但架构要留余地（`docs/design.md` 第 13 节）。
- **成员模型的原则**（机主 2026-11-19 定，取代原来的"成员模型的取舍"）：普通用户的正常操作必须一次成功。安全上只保两件事：
  丢失的设备被移除后不再收到新内容（不经一次新的配对回不来）；陌生人没有配对码进不来。传输内容始终端到端加密。不防"拿到设备密钥后伪造历史记录"这类对手——
  出现这种情况时允许各设备的成员名单不一致或被移除的设备混回来。今后每条规则都要先回答："它会不会让一次正常操作失败、等待或要求用户重新配对？"
  会，就不要。
- **安全的分寸**（机主 2026-11-20 定，适用于整个项目）：安全不能妨碍功能的正常使用。只主动防御**常见的**安全问题和**高危**风险；
  罕见、需要特殊条件、细枝末节的风险不写代码去屏蔽，先列给机主（说清楚多罕见、修了会怎样影响使用），机主同意才处理。
  **安全审查由主管判断**（机主 2026-11-20 定）：改动和安全相关或很敏感（加密、密钥与身份、配对准入、对外暴露的接口等）时做一次独立审查；
  拿不准就先问机主；普通改动不做安全审查。
  **审查发现的问题一律不直接修**：先把问题列给机主（每条说清楚影响和修的代价），由机主决定修哪些。
- **发布前不做任何向后兼容**：应用尚未发布，不写数据迁移、不回退到旧的文件位置 / 设置格式 / 字段名、不按"新装还是老用户"区分行为、
  不与旧版本的对端协商格式。有不兼容的改动就删数据目录或重装应用（用户 2026-11-17 明确要求；兼容代码已经引起过 bug）。
- 平台顺序：Windows、Android、命令行端和服务端先做，然后是 iOS。不用 Electron。
- git：每个阶段完成并经核对后提交到 `main` 并推送到 `origin`（用户已授权推送到这个私有仓库）。在新平台上开发时用单独的分支。

## 工作方式

- 主管（主会话）负责分工、独立复跑测试核对结果、提交。agent 报告里的测试结果要自己复跑确认；
  没复跑的在汇报和提交说明里标明是"工程师报告"。
- 模型分配：需要判断力的设计工作用 Fable；范围明确的执行工作用 Opus 5.5；
- 各模块有归属，agent 只改自己归属的目录；并行时给 agent 独立的 `CARGO_TARGET_DIR`，避免互相等文件锁，
  但一份要占 2–14 GB：同时最多 2–3 个，放在仓库根目录 `target-*`，阶段结束（agent 下线）时删掉，端到端测试的工作目录也一样
  （2026-11-17 曾因 10 个 target 目录占满约 90 GB 磁盘）。
- 不以历史记录里的偶发失败为发布阻碍：真机回归测通过就算通过，不去追查当时没复现的旧问题，除非它再次出现。
- 回归测试从简：抓主路径、每项一次，不做完整的大回归。
- 不要凭记忆写 iroh 代码：1.0 之后接口变化很大，以 docs.rs 和 cargo registry 里的源码为准。
- 面向用户的构建里不得有可被外部触发的调试入口。测试钩子和调试启动参数由编译期开关 `FB_TEST_HOOKS` 控制，默认关闭。
- 线上格式、数据库布局、公开接口有变化时，在提交说明和对应文档里写明，并让依赖方跟进。

## 常用命令

下面的命令在 Windows、macOS、Linux 上写法相同，前提是 `cargo`、`flutter`、`python` 在 PATH 里。
各台开发机如何把工具链放进 PATH，见 `docs/dev-environment.md`。
到目前为止它们只在 Windows 上实际运行过；在别的系统上第一次运行时遇到的问题记进 `docs/dev-environment.md`。

```
# Rust：四个 crate 的测试与静态检查（在仓库根目录）
cargo test -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo clippy --all-targets -p ferrybeam-core -p ferrybeam-cli -p ferrybeam-api -p ferrybeam-server
cargo fmt --check

# 核心库的 Android 交叉检查（需要 Android NDK 和 cargo-ndk）
cargo ndk -t arm64-v8a check -p ferrybeam-core

# 命令行端冒烟：同机多个实例完成配对、互传、续传等 8 个场景（macOS / Linux 上用 python3）
# 脚本会按系统自动找 target/release 下的可执行文件，也可以用 --bin 指定
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py

# 应用：静态分析、组件测试、构建（在 app/ 目录）
flutter analyze
flutter test
flutter build windows | apk | ios | macos        # 能构建哪些取决于所在的系统

# 服务端：本机开发用的容器（需要 Docker）
docker compose -f deploy/dev/docker-compose.yml up --build
```

只在特定平台上可用的脚本：

| 脚本 | 平台 | 作用 |
|---|---|---|
| `app/tool/build_test_hooks.ps1` | Windows（PowerShell） | 构建带测试钩子的 Windows 包和 Android 安装包，供下面的脚本使用 |
| `app/tool/e2e_windows.ps1` | Windows | Windows 图形端双实例端到端，含 1 GB 强杀续传；`-Policy offline` 测纯局域网 |
| `app/tool/e2e_cli_gui.ps1` | Windows | 命令行端与图形端互传 |
| `app/tool/android_followup.ps1` | Windows + 已连接的 Android 手机 | 真机全流程 |
| `app/tool/link_windows_plugins.ps1` | Windows | 未开启开发者模式时，为 Flutter 插件建立目录联接 |

这些端到端脚本目前只有 PowerShell 版本，驱动的是 Windows 上的可执行文件。在 macOS 上做 iOS 或 macOS 端时，
需要写对应的脚本，而不是直接运行它们；它们用到的测试钩子（启动参数）是跨平台的，见 `docs/app.md`。
