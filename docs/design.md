# FerryBeam 第一期设计规格

本文档是第一期开发的唯一规格来源。各模块负责人按此实现；如需偏离，必须在自己模块的
`docs/` 说明里写明"偏离了什么、为什么"，并在交付报告里指出。

- 产品定位：在同一个人的多台设备之间共享文字和文件，自动选择可用的连接方式。
- 第一期交付：Windows 图形端、Android 端、命令行端、服务端（限速中转 + 推送 + 文字信箱）。
- 不在第一期：iOS / macOS / Linux 图形端、蓝牙、Wi-Fi Direct、应用内开热点、
  自带存储当文件信箱、设备互相中转、分享给他人的设备、账号体系。

## 1. 仓库结构与归属

```
Cargo.toml                 工作区（成员 crates/*，不含 app/）
crates/
  ferrybeam-api/           服务端 HTTP 接口的类型、请求签名与验签（不依赖 iroh）   [服务端负责人]
  ferrybeam-server/        可执行文件 ferrybeam-server（axum + SQLite）            [服务端负责人]
  ferrybeam-core/          核心库：身份、设备圈、日志同步、文件传输、连接策略、存储 [核心负责人]
  ferrybeam-cli/           可执行文件 ferrybeam（命令行端，也是协议测试工具）       [核心负责人]
app/                       Flutter 应用（Windows + Android）                        [应用负责人]
  rust/                    flutter_rust_bridge 桥接 crate，依赖 ferrybeam-core
deploy/                    docker-compose、iroh-relay 配置、部署说明                [服务端负责人]
docs/                      设计与各模块说明
scripts/env.ps1, env.sh    设置本机工具链环境变量
```

规则：只修改自己归属的目录。需要别的模块改动时，在交付报告里提出，由主管协调。
根目录 `Cargo.toml`、`docs/design.md`、`scripts/` 归主管。

## 2. 技术栈

| 部分 | 选择 |
|---|---|
| 语言 | Rust stable（核心、命令行、服务端），Dart / Flutter stable（界面） |
| 网络 | iroh 1.x（当前 1.4.x）。按设备公钥拨号，QUIC，自动打洞与中转回落 |
| 局域网发现 | iroh 的 mDNS 地址查找（`iroh-mdns-address-lookup` 或同类官方 crate） |
| 本地存储 | SQLite（rusqlite，bundled） |
| 线上消息编码 | Protobuf（prost）。所有消息必须能向前兼容地加字段 |
| 服务端 | axum + SQLite；中转直接使用官方 `iroh-relay` |
| 桥接 | flutter_rust_bridge 2.x |
| 推送 | FCM（HTTP v1 接口） |

**关于 iroh 的硬性要求**：iroh 1.0 在 2026 年 6 月才发布，接口名称与旧版本差别很大
（例如 `EndpointId` / `EndpointAddr` / `address_lookup`，不再叫 NodeId / discovery）。
不要凭记忆写 iroh 代码，以 docs.rs 和 `~/.cargo/registry` 里的实际源码为准。已核实的事实：

- `Endpoint::builder(presets::N0)`、`Builder::empty()`、`.secret_key()`、`.alpns()`、
  `.relay_mode(RelayMode::Custom(..))`、`.address_lookup(..)`、`.hooks(..)`、`.bind()`。
- `Connection::remote_id()`、`open_bi/accept_bi`、`paths()`、`paths_stream()`、`path_events()`
  用于判断当前走直连还是中转。
- 测试用进程内中转：`iroh` 的 `test-utils` 特性，`iroh::test_utils::run_relay_server()`。
- `iroh-relay` 支持按连接限速（`[limits.client.rx] bytes_per_second`）和访问控制
  （`access.http.url` 回调：中转对每个连接 POST 到该地址，请求头 `X-Iroh-Endpoint-Id`，
  返回 200 且正文为 `true` 才放行）。`--dev` 模式在 3340 端口提供明文 HTTP。

## 3. 身份、设备圈、配对

### 3.1 身份

- 每台设备首次启动生成 Ed25519 密钥，即 iroh 的 `SecretKey`；公钥即 `EndpointId`，是设备的唯一标识。
- 文本表示统一用 32 字节公钥的小写十六进制（64 字符）。
- 设备信息：`name`（用户可改）、`platform`（`windows|android|linux|macos|ios|cli`）。
- 私钥存储：核心库接受外部提供的"密钥保护器"接口（包裹 / 解包字节）。
  Windows 用 DPAPI，Android 用 Keystore 包裹的 AES 密钥，命令行端用权限受限的文件。

### 3.2 设备圈

- 设备圈 = 一个随机的 `circle_id`（16 字节）+ 成员名单。
- 一台设备同一时刻只属于一个设备圈。全新设备启动时自成一个只有自己的圈。
- 成员变更（加入、移除、改名、更新中转地址）都是日志里的操作（见第 4 节），因此随同步自动传播。
- 所有操作由作者设备的私钥签名。新设备可以向其他成员出示"由某成员签名的加入操作"来证明自己的成员资格，
  不必等对方先同步到。
- 只接受当前成员的连接（配对连接除外）。被移除的设备立即被拒绝。

### 3.3 配对

- 协议标识（ALPN）：`ferrybeam/pair/1`。
- 发起方（已在圈内的设备）生成配对票据：`{host EndpointId, 中转地址, 直连地址列表, 一次性密钥 16 字节, 过期时间}`，
  编码为字符串 `ferrybeam:pair:<base64url>`，同时显示为二维码。有效期 10 分钟，只能用一次。
- 加入方用票据里的地址连接发起方，出示一次性密钥和自己的设备信息。
- 发起方校验密钥后，向界面发出"某设备请求加入"的确认事件；用户确认后写入"成员加入"操作，
  并把设备圈快照（`circle_id`、成员名单、必要的历史操作）发给加入方。
- 加入方原来的单人圈被放弃，采用发起方的圈；它本地已有的时间线内容保留并同步到新圈。
- 票据里带直连地址，所以在没有互联网的局域网（热点、USB 网络共享）里也能配对。

## 4. 操作日志与同步

### 4.1 模型

- 每台设备维护一份只追加的操作日志；每条操作由 `(author EndpointId, seq)` 唯一标识，`seq` 从 1 递增。
- 操作字段：`author`、`seq`、`timestamp`（混合逻辑时钟）、`body`、`signature`。
- 操作类型（第一期）：
  - `Text { text }`
  - `File { name, size, mime, batch_id?, rel_path? }`：只是条目，不含内容
  - `Delete { target }`：删除某条时间线条目（墓碑）
  - `MemberAdd { device }`、`MemberRemove { device }`、`DeviceInfo { name, platform, relay_url }`
- 时间线 = 圈内所有 `Text` / `File` 操作按时间戳排序，去掉被删除的。整个圈共用一条时间线。
- 文件夹按带相对路径（`rel_path`）、同一 `batch_id` 的多个 `File` 处理。

### 4.2 同步协议

- ALPN：`ferrybeam/sync/1`。
- 连接建立后双方交换各自的版本向量（每个作者已连续收到的最大 `seq`），互相补发对方缺的操作。
- 连接保持期间，新产生的操作实时推给对方。
- 操作是幂等的：重复收到、乱序收到、从信箱和直连各收到一次，结果都一样。
- 收到操作必须验证签名，并检查作者在本地视图里是成员（或该操作本身能证明其成员资格）。

### 4.3 离线信箱（仅文字和小操作）

- 目标设备不在线时，把操作加密后投递到服务端信箱（第 7 节）。
- 只投递小操作：`Text`、`File` 条目、`Delete`、成员类操作。单个信封不超过 16 KB；
  超过 16 KB 的文字不走信箱，等直连同步。
- 加密：用接收方公钥做匿名封装（一次性 X25519 密钥 + AEAD，接收方 X25519 公钥由其 Ed25519 公钥换算）。
  信封内是带签名的操作，所以服务端既看不到内容也无法伪造。
- 已知局限：静态密钥，没有前向保密。

## 5. 文件传输

- ALPN：`ferrybeam/xfer/1`。接收方发起拉取。
- 请求：`{ 条目 (author, seq), offset }`；响应：头部 `{ size }`，随后是从 `offset` 起的原始字节，
  结尾是 `{ blake3 整文件哈希 }`。
- 每个文件一条 QUIC 双向流；同一连接上可并发多条。
- 断点续传：接收方把内容写入 `<目标>.fbpart`，记录已收长度；重连后从该偏移继续；
  完成后校验整文件 BLAKE3，通过才改名为最终文件名。重名时自动加序号，不覆盖已有文件。
- 来源选择：先找条目作者；作者不可达时，询问其他在线成员是否持有该文件的完整内容。
- 发送方只引用本地文件路径，不复制。若源文件在传输前被改动或删除，条目标记为"来源不可用"。
- 自动下载：每台设备有"自动下载大小上限"设置（桌面默认不限，手机默认 20 MB）；超过的由用户手动触发。

## 6. 连接与中转策略

- iroh 自动在局域网直连、打洞直连、中转之间选路，并在路径变化时切换。
- 核心库对每个对端暴露连接状态：`Offline | Relay | Direct`，界面始终显示。
- 中转策略（按设备圈设置，存本地）：
  - `Default`：操作同步随意走中转；文件在中转上传输时，小于 20 MB 直接传，
    大于等于 20 MB 暂停并发出"需要确认"事件，用户可选"继续走中转"或"等直连"。
  - `DirectOnly`：中转只用于协调打洞和同步小操作；文件字节必须等路径变为 `Direct` 才发送。
  - `Offline`：不连接任何服务器（不设中转、不访问服务端），只靠 mDNS 和票据里的直连地址。
- 中转地址配置：默认官方中转；用户可填自建中转地址。未配置官方中转的开发阶段，使用 iroh 公共中转（`presets::N0`）。
- 设备把自己使用的中转地址写进 `DeviceInfo` 操作，圈内其他设备据此拨号，不依赖第三方地址查询服务。
- 传输中路径从中转变为直连（或反过来）时，传输不中断；策略检查在每次路径变化时重新执行。

## 7. 服务端

两个进程：官方 `iroh-relay`（限速转发）和自写的 `ferrybeam-server`（推送令牌、文字信箱、唤醒）。

### 7.1 请求鉴权（`ferrybeam-api` 提供签名与验签函数，核心库和服务端共用）

每个请求带四个请求头：

```
X-FB-Device:    设备公钥，64 位小写十六进制
X-FB-Timestamp: Unix 毫秒时间戳
X-FB-Nonce:     16 字节随机数的十六进制
X-FB-Signature: Ed25519 签名的十六进制
```

签名内容（UTF-8，`\n` 分隔）：

```
FB1\n<METHOD>\n<路径含查询串>\n<Timestamp>\n<Nonce>\n<请求体 SHA-256 的十六进制>
```

服务端校验：时间戳与服务器时间相差不超过 5 分钟；同一设备的 Nonce 在该窗口内不可重复；签名有效。

### 7.2 接口

| 方法与路径 | 作用 | 说明 |
|---|---|---|
| `GET /healthz` | 健康检查 | 无需鉴权 |
| `PUT /v1/device` | 注册或更新本设备 | JSON：`{platform, push: {provider:"fcm", token} \| null, allow: [公钥…]}`；`allow` 是允许给我投递的设备（即圈内其他成员） |
| `DELETE /v1/device` | 注销本设备并清空信箱 | |
| `POST /v1/mailbox/{recipient}` | 向某设备信箱投递一个信封 | 请求体是原始字节（`application/octet-stream`）；返回 `201 {id}` |
| `GET /v1/mailbox?limit=N` | 读取自己信箱 | 返回 `{messages:[{id, sender, received_at_ms, payload_b64}], more}`，按 `id` 升序 |
| `POST /v1/mailbox/ack` | 确认已收 | JSON：`{up_to_id}`，删除不大于该 id 的信封 |
| `POST /v1/wake/{recipient}` | 请求唤醒某设备 | 返回 `202`；只发推送，不存任何东西 |
| `POST /internal/relay-auth` | 供 iroh-relay 回调 | Bearer 令牌鉴权；读 `X-Iroh-Endpoint-Id`；设备已注册返回 `200 true`，否则 `200 false` |

- 错误格式：`{"error": {"code": "<机器可读>", "message": "<人可读>"}}`。
- 错误码与状态：`unauthorized` 401、`forbidden`（发送方不在接收方 `allow` 里）403、`not_found`（接收方未注册）404、
  `too_large`（信封超过 16 KB）413、`mailbox_full`（接收方信箱超过 1 MB）409、`rate_limited` 429。
- 限额（均可配置）：单信封 16 KB；每设备信箱 1 MB；信封 7 天过期；按设备和按 IP 的请求限速。

### 7.3 推送

- 投递信封或收到唤醒请求时，如果接收方登记了推送令牌，发一条 FCM 高优先级数据消息：
  `{"t": "mail" | "wake", "from": "<发送方公钥>", "p": "<信封 base64，仅当不超过 3000 字符时内嵌>"}`。
- 未配置 FCM 凭证时，推送发送器是空实现（只记日志），其余功能照常工作。
- FCM 凭证通过配置文件指向服务账号 JSON，不进仓库。

### 7.4 部署

- `deploy/docker-compose.yml`：`iroh-relay`（官方镜像）+ `ferrybeam-server`。
- `iroh-relay` 配置：按连接限速（初始 128 KiB/s，可调）；访问控制用 HTTP 回调指向 `ferrybeam-server`。
- 第一期没有"每日限量"，只有限速。

## 8. 核心库对外接口

核心库对界面和命令行暴露一个 `Node` 门面，界面层不直接接触 iroh 或数据库。接口形状如下
（具体签名由核心负责人确定并写入 `docs/core-api.md`）：

```
Node::start(config) -> Node                 config: 数据目录、设备名、平台、服务端地址、中转地址、密钥保护器
node.device() / node.circle()               本机信息；成员名单及每个成员的连接状态
node.create_pairing_ticket() -> String      生成票据
node.join(ticket)                           用票据加入
node.respond_pairing(request_id, accept)    回应加入请求
node.remove_member(id) / node.rename(name)
node.send_text(text) / node.send_files(paths)
node.timeline(before, limit) -> [Item]      分页读时间线；Item 含文件的本地状态与进度
node.download(item) / node.cancel(item) / node.confirm_relay(item, allow) / node.delete(item)
node.settings() / node.set_settings(..)     中转策略、自动下载上限、下载目录、中转与服务端地址
node.set_push_token(token)                  登记推送令牌
node.handle_push(payload)                   被推送唤醒时调用：解密内嵌信封、拉信箱、尝试连接
node.events() -> Stream<Event>              TimelineChanged / TransferProgress / PeerState / PairingRequest / RelayConfirmNeeded / Error
node.shutdown()
```

要求：

- `Node` 可以在没有界面的情况下运行（Android 被推送唤醒时界面可能不存在）。
- 所有接口可从多线程调用；事件流支持多个订阅者。
- 断网、无服务端、无中转时接口不得卡死，退化为仅局域网。

## 9. 应用（Flutter）

- 包名 / 应用 ID：`app.ferrybeam`；显示名 FerryBeam。
- Dart 侧定义抽象接口 `FerryBeamBackend`（与第 8 节一一对应），有两个实现：
  `FakeBackend`（内存假数据，用于界面开发和组件测试）和 `RustBackend`（经 flutter_rust_bridge 调核心库）。
- 页面：
  - 时间线（主页面）：消息与文件条目、发送框、附件按钮、每条文件的状态与进度、顶部显示各设备连接状态。
  - 设备：成员名单、连接方式（直连 / 中转 / 离线）、改名、移除、添加设备（显示二维码与票据字符串 / 扫码或粘贴票据）。
  - 设置：中转策略、自动下载上限、下载目录、自建中转地址、关于。
- Windows：托盘常驻、单实例、开机自启（可关）、拖放文件发送、粘贴剪贴板发送、系统通知。
- Android：系统分享菜单接收（文字与文件）、扫码配对、传输时前台服务并显示进度通知、
  FCM 唤醒后调用 `handle_push`、文件保存到"下载/FerryBeam"、申请 mDNS 所需的组播锁。
- 界面语言：中文和英文，跟随系统。

## 10. 安全要求

- 在线传输全程由 iroh 的 QUIC TLS 1.3 加密，并以设备密钥互相认证。
- 只接受成员的 `sync` / `xfer` 连接；`pair` 连接必须出示有效的一次性密钥，失败若干次后票据作废。
- 所有来自对端的输入都按不可信处理：文件名要清洗（去掉路径分隔符、`..`、保留名），
  大小和数量要有上限，写文件只能落在下载目录内。
- 日志里不得出现私钥、票据密钥、消息正文。

## 11. 测试与验收

每个模块自带自动化测试；交付时必须实际运行并报告结果。

- 核心库：单元测试覆盖日志合并、签名校验、成员变更、文件名清洗；集成测试在同一进程起多个 `Node`
  加进程内中转，覆盖配对、文字同步、文件传输、断点续传、三种中转策略、成员移除后拒绝连接。
- 服务端：鉴权、每个接口的成功与错误路径、限额、过期清理、中转回调。
- 应用：`FakeBackend` 上的组件测试；`flutter analyze` 无错误。
- 端到端验收（第一期完成的标准）：
  1. Windows 端与 Android 端扫码配对成功。
  2. 双向发送文字，两端时间线一致。
  3. 双向发送文件（含一个大于 100 MB 的文件），哈希一致；传输中断开网络再恢复，能续传。
  4. 手机在后台时电脑发文字，手机能收到（需要 FCM 配置；未配置时此项记为待验）。
  5. 断开互联网，仅通过同一局域网，1–3 项仍然成立。
  6. `DirectOnly` 策略下，路径为中转时文件不传输，变为直连后自动开始。
  7. 命令行端能与图形端配对并互传。

## 12. 本机开发环境

- 每条命令开始前先加载环境：PowerShell 用 `. D:\pro\anysend\scripts\env.ps1`，bash 用 `source /d/pro/anysend/scripts/env.sh`。
- 工具位置：Rust 在 `%USERPROFILE%\.cargo\bin`；Flutter 在 `D:\program\flutter`；
  Android SDK 在 `D:\program\android-sdk`；adb 在 `D:\program\adb\platform-tools`；JDK 21 在 `C:\Program Files\Zulu\zulu-21`。
- 测试手机通过 USB 连接，用 adb 安装调试。

## 13. 为账号与订阅预留的架构约束（第一期不实现）

产品方向：免费的官方中转限制速度和文件大小；以后提供付费订阅解除限制，并可能引入用户系统。
第一期不实现账号、支付和订阅，但下面的约束从现在起就要遵守，避免以后推翻重来。

**不变的部分**

- 设备身份始终是设备密钥；设备圈、配对、同步、端到端加密都不依赖账号。账号是叠加在设备密钥之上的可选层：
  一个账号绑定若干设备公钥（设备用私钥签名来证明归属），不替代它们。
- 服务端永远拿不到内容密钥。引入账号后服务端多知道的只有"哪些设备属于同一个账号"和订阅状态。
- 未登录、未订阅的用户必须始终可以完整使用局域网功能和免费额度内的互联网功能。

**现在就要守住的接口约束**

- 限制由服务端说了算，客户端不写死。官方中转的地址、文件大小上限、信箱限额等，客户端在"自动"模式下应当从
  服务端登记响应里读取（登记响应已有 `limits`，后续在其中或并列字段里扩展中转地址、大小上限、套餐标识）；
  构建参数只作为拿不到服务端配置时的兜底。这样调整限制、给订阅用户下发不同的中转，都不需要发新版本。
- 中转不假设只有一个。每台设备把自己使用的中转地址告诉圈内其他设备（已实现），客户端和服务端都不得假设
  全圈共用同一个中转。订阅版中转 = 另一个中转地址 + 另一条准入规则。
- 准入与限额的判定点集中在两处：中转的访问回调（`/internal/relay-auth`）和服务端的限额检查。以后按套餐区分，
  只改这两处的判定依据，不改客户端协议。
- 接口保持可扩展：路径带版本（`/v1`）；JSON 的请求与响应都要容忍未知字段；Protobuf 消息只增不改字段号；
  错误码是开放集合，客户端对不认识的错误码要有兜底文案。
- 客户端界面里凡是提示"受限"的地方（线路较慢、文件超过上限），文案结构要能在末尾加一个操作入口；
  第一期不出现任何与付费有关的文字。
- 服务端的数据模型以设备公钥为主键。以后新增账号表和订阅表时通过关联表挂到设备上，不改现有表的主键含义。

**留到那时再定的问题**

- 订阅绑定到账号还是设备圈；跨应用商店的购买凭证如何统一。
- 是否需要按设备计量的硬流量限制（需要在 iroh 中转程序之上加计量，现有中转只能按连接限速）。
- 引入账号后的隐私政策与数据保留。
