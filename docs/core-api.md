# ferrybeam-core 接口说明

本文档描述核心库 `crates/ferrybeam-core` 对外的全部接口，目标是：只看这份文档就能写出命令行端和
Dart（flutter_rust_bridge）绑定。规格见 `docs/design.md`；与规格不一致的地方集中列在第 14 节；
成员模型（谁算成员、移除为什么是终局的）在第 13 节。

目录：1 概览 · 2 生命周期与线程 · 3 配置 · 4 数据类型 · 5 方法 · 6 事件 · 7 错误码 · 8 密钥保护器 ·
9 离线投递（服务端客户端） · 10 线上协议 · 11 限制与行为细节 · 12 用法示例与绑定建议 · 13 成员模型 · 14 与规格的偏离 · 15 状态

---

## 1. 概览

```toml
[dependencies]
ferrybeam-core = { path = "../ferrybeam-core" }     # 不要开 test-utils 特性
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

- 入口类型是 `ferrybeam_core::Node`。界面层和命令行端不接触 iroh、SQLite。
- 所有公开数据类型都实现了 `Clone + Debug + serde::Serialize`（JSON 形状见第 4 节），可直接用于 `--json` 输出。
- 一个数据目录同一时刻只能有一个运行中的 `Node`（文件锁）。数据目录里有：
  `identity.key`（经密钥保护器包裹的设备私钥）、`ferrybeam.db`（SQLite）、`lock`、默认下载目录 `downloads/`。
- 数据库布局版本是 2。打开旧布局的数据库时 `Node::start` 返回 `storage` 错误（文案提示删除数据目录），**不做迁移**：
  产品尚未发布，线上格式和数据库在安全修复时一并改了，旧数据目录需要整个删除后重新配对。
- 不需要 `protoc`：线上消息用 prost 的派生宏手写，在 `ferrybeam_core::proto`。
- `test-utils` 特性只给测试用（进程内中转的自签证书、仅中转端点、路径覆盖、限速），发布构建不得开启。

## 2. 生命周期与线程模型

### 2.1 两种启动方式

| 方式 | 签名 | 适用 |
|---|---|---|
| 独占实例 | `async fn Node::start(config: NodeConfig) -> Result<Node>` | 命令行端、测试。必须在 Tokio 运行时内调用；后台任务跑在调用者的运行时上。 |
| 进程级共享实例 | `async fn Node::start_shared(config) -> Result<Arc<Node>>` | 应用。核心库自带一个 Tokio 运行时（多线程，2–4 个工作线程，线程名 `ferrybeam`，进程存活期间不销毁），节点跑在它上面。可在任何执行器上 await。 |
| 同上，阻塞版 | `fn Node::start_shared_blocking(config) -> Result<Arc<Node>>` | 没有异步运行时的线程（Kotlin/JNI、普通线程）。**不能在异步代码里调用**（Tokio 会 panic）。 |

`start_shared` 是幂等的：以规范化后的 `data_dir` 为键，同一目录的重复调用返回**同一个** `Arc<Node>`，
并忽略其余配置项；`shutdown()` 之后再次调用会启动一个新实例。Android 上 Kotlin 侧和 Dart 侧各调一次即可拿到同一实例
（已由集成测试 `tests/shared.rs` 验证：指针相等、目录写法不同也命中、关闭后可重开）。

`Node::start` 的行为：

1. 创建数据目录，取得目录锁；被占用返回 `Error::DataDirLocked`。
2. 读取或新建设备密钥（经 `KeyProtector`）；首次启动时新建单人设备圈并写入第一条 `DeviceInfo` 操作。
3. 读取设置。**配置了服务端**（`server_url` 设置非空、未传自定义 `offline_delivery`、策略不是 `Offline`）时，
   先向服务端登记（`PUT /v1/device`），最多等 `Tuning::server_register_timeout`（默认 3 秒）——官方中转拒绝未登记的设备。
   登记失败或超时**不影响启动**，改在后台按退避重试，成功后让 iroh 重新连中转（见第 9 节）。没有配置服务端时这一步什么也不做。
4. 绑定 iroh 端点（优先复用上次的 UDP 端口），注册三个协议，启动 mDNS（可关）。
5. 给圈内每个其他成员启动一个拨号循环；启动服务端客户端的后台任务（读信箱、补投、唤醒）；恢复上次未完成的下载。
6. 除第 3 步的短暂登记外**不等待任何服务器**：没有网络、没有中转、服务端不可达时照常返回，退化为仅局域网。

`fn Node::is_initialized(data_dir: &Path) -> bool`：目录里是否已有设备身份（命令行 `init` 用）。

### 2.2 线程与调用约定

- `Node: Send + Sync`。所有方法可从任意线程并发调用。
- **同步方法**（非 `async`）不需要运行时上下文，普通线程可直接调用；它们触发的后台工作跑在节点自己的运行时上。
  同步方法只做内存和 SQLite 操作，通常在毫秒级返回，但会短暂阻塞调用线程，不要在 UI 帧回调里批量调用。
- **`async` 方法**需要在某个 Tokio 运行时里 await（FRB 的运行时即可），或者在无运行时的线程里用
  `node.block_on(node.join(ticket))`（`fn block_on<F: Future>(&self, f: F) -> F::Output`，同样不能在异步代码里调用）。
- 事件流不重放历史（见第 6 节），所以**一切状态都可重读**：`device()`、`circle()`、`timeline()`、`item()`、
  `settings()`、`pending_pairing_requests()`。界面晚于事件启动时，先订阅事件，再重读一遍状态。

### 2.3 关闭

- `async fn shutdown(&self)`：优雅关闭所有连接、停止全部后台任务、释放目录锁。幂等。之后该实例的方法返回
  `Error::Shutdown` 或空结果，不能再用；同一目录可以立即再次 `start`。
  未完成的下载保留 `.fbpart` 和状态，下次启动自动继续。
  关闭前会先等"已经回答、应答还在路上"的配对请求送达（最多 5 秒），所以 `respond_pairing(.., true)` 之后立刻 `shutdown()` 是安全的。
  端点的关闭在后台完成，`shutdown()` 只等有用的那一段：有连接时最多 1 秒（让对端收到关闭通知），没有连接时约 0.15 秒；
  不再等待对离线成员的拨号排空（以前约 3 秒）。同一进程里关闭后立即重开时，新实例会先等旧端点放开 UDP 端口（最多 5 秒），以便沿用原端口。
  `shutdown()` 返回时，数据目录里的一切都已释放：数据库连接已关闭（`ferrybeam.db` 及其 `-wal`、`-shm`）、下载中的 `.fbpart`
  和正在提供的源文件句柄已关闭、目录锁已放开——可以立刻删除整个数据目录（应用内"重置"），共享实例也一样。
  关闭之后该实例的所有方法返回 `Error::Shutdown`。
- 直接 drop 一个独占 `Node` 也会停止它（不做优雅的连接关闭，对端要等超时才发现）。共享实例由进程级表持有，不会被 drop，
  只能 `shutdown()`。
- 进程被杀：数据库使用 WAL，状态不丢；下载从 `.fbpart` 的实际长度续传。

### 2.4 发布构建注意

不要在任何 profile 里设 `panic = "abort"`（iroh 在 Android 上的 DNS 回退依赖 unwind）。核心库自身没有设置。

## 3. 配置

```rust
pub struct NodeConfig {
    pub data_dir: PathBuf,                 // 必填
    pub device_name: String,               // 仅首次启动时使用；空串则用设备 ID 前 10 位
    pub platform: Platform,                // 本机平台
    pub server_url: Option<String>,        // server_url 设置的初始值；为 None 时核心库从不访问服务端
    pub default_relays: Vec<String>,       // 官方中转地址；空 = iroh 公共中转（开发阶段默认）
    pub key_protector: Arc<dyn KeyProtector>,          // 默认 PlainKeyProtector，见第 8 节
    pub offline_delivery: Option<Arc<dyn OfflineDelivery>>, // 默认 None = 内置服务端客户端；Some = 只调它的 deliver，见第 9 节
    pub default_download_dir: Option<PathBuf>,         // 默认 <data_dir>/downloads
    pub initial_relay_policy: Option<RelayPolicy>,     // 尚未保存过策略时使用；默认 Default
    pub enable_mdns: bool,                 // 默认 true
    pub tuning: Tuning,                    // 超时与上限，默认值即规格值
}
impl NodeConfig { pub fn new(data_dir, device_name, platform) -> Self }   // 其余取默认
```

`Tuning` 的默认值：`relay_confirm_threshold` 20 MiB；`ticket_ttl` 10 分钟；`pairing_response_timeout` 120 秒；
`pairing_max_failures` 5；`dial_timeout` 20 秒；`reconnect_min` 0.5 秒、`reconnect_max` 30 秒（指数退避）；
`relay_grace` 15 秒（见 11.4）；`max_concurrent_downloads` 4；`event_capacity` 1024。
磁盘保护（见 11.7）：`max_file_size` 64 GiB（单个文件的硬上限，超过的一律不下载，手动也不行）；`min_free_space` 1 GiB
（下载完成后必须仍留出的空间，实际取它与所在卷容量 1/10 中较小者）；`stale_part_after` 7 天（启动时清理多久没变化的 `.fbpart`）。
服务端相关（第 9 节）：`server_register_timeout` 3 秒（启动时等登记的上限）；`server_request_timeout` 15 秒（其余每个请求）；
`mailbox_poll_interval` 60 秒（运行期间定期读信箱的间隔，桌面端没有推送靠它）；`server_retry_min` 2 秒、`server_retry_max` 300 秒
（登记、投递、读信箱失败后的指数退避）；`wake_interval` 120 秒（同一设备两次唤醒的最短间隔）；
`mailbox_refused_report_after` 10 分钟（某成员持续拒收多久才发 `mailbox_forbidden` 事件）。

中转地址的优先级：策略为 `Offline` → 不配置任何中转；否则 设置里的 `relay_url` → `default_relays` → iroh 公共中转。
核心库只用 iroh 的 `presets::Minimal`，**不启用** n0 的 DNS / pkarr 地址发布，设备地址只通过票据、`DeviceInfo` 操作、
mDNS 和"上次直连地址"传播。

## 4. 数据类型

文本表示与 JSON：

| 类型 | 说明 | 文本 / JSON |
|---|---|---|
| `DeviceId` | 32 字节 Ed25519 公钥 = iroh `EndpointId` | 64 位小写十六进制；`FromStr`、`Display`、`short()`（前 10 位） |
| `CircleId` | 16 字节随机数 | 32 位十六进制 |
| `ItemId { author: DeviceId, seq: u64 }` | 一条操作 / 时间线条目的标识 | `<author 十六进制>:<seq>`；`FromStr`、`Display` |
| `Platform` | `Windows \| Android \| Linux \| Macos \| Ios \| Cli` | 小写：`windows` … `cli` |
| `ConnState` | `Offline \| Relay \| Direct` | `offline` / `relay` / `direct` |
| `RelayPolicy` | `Default \| DirectOnly \| Offline` | `default` / `direct_only` / `offline`；`FromStr` 也接受 `direct-only` |
| `FileState` | 见 4.2 | snake_case |
| `ErrorCode` | 见第 7 节 | snake_case；`as_str()`、`parse()` |

```rust
pub struct DeviceInfo { id, name, platform, relay_url: Option<String>, direct_addrs: Vec<String> }
pub struct Member { id, name, platform, relay_url: Option<String>, is_self: bool,
                    state: ConnState,   // 自己恒为 Offline
                    in_sync: bool }     // 见 5.2
pub struct Circle { id: CircleId, members: Vec<Member> }   // 只含在册成员；自己排第一，其余按名字
pub struct Settings { relay_policy, auto_download_limit: Option<u64>, download_dir: PathBuf,
                      relay_url: Option<String>, server_url: Option<String> }
pub struct PairingRequestInfo { request_id: u64, device: DeviceId, name: String, platform: Platform }
pub struct ServerStatus { configured: bool,   // 设了 server_url 且使用内置客户端
                          active: bool,       // configured 且策略不是 Offline
                          registered: bool,   // 服务端持有本机登记（就本机所知）
                          pending_deliveries: u64 }  // 待投递队列长度（每个操作 × 每个接收方算一条）
```

### 4.1 时间线条目

```rust
pub struct TimelineItem {
    pub id: ItemId,
    pub timestamp_ms: u64,     // 混合逻辑时钟的毫秒部分（Unix 毫秒），用于显示
    pub hlc: u64,              // 完整时间戳；排序键是 (hlc, id.author, id.seq)
    pub author_name: String,   // 查询时作者的当前名字
    pub is_mine: bool,
    pub content: ItemContent,  // JSON 中被展平
}
pub enum ItemContent { Text { text: String }, File(FileItem) }
pub struct FileItem {
    pub name: String,              // 发送方给的原始文件名，仅用于显示（落盘用清洗后的名字）
    pub size: u64,
    pub mime: String,
    pub batch_id: Option<String>,  // 同一次发送的多个文件共用（十六进制）；单个文件为 None
    pub rel_path: Option<String>,  // 文件夹内相对路径 "目录名/子目录/文件名"，用 / 分隔；非文件夹为 None
    pub state: FileState,
    pub bytes_done: u64,           // Local / Done 时等于 size；下载中每秒落库一次（实时进度看事件）
    pub local_path: Option<PathBuf>, // Local：源文件；Done：保存位置
    pub error: Option<String>,     // 英文说明，仅供日志
    pub error_code: Option<ErrorCode>, // Failed / SourceUnavailable 的机器可读原因，界面据此本地化
    pub path: ConnState,           // 正在进行的下载当前走的路径；没有传输连接时为 Offline
    pub done_path: Option<ConnState>, // 仅本机下载完成的条目：完成时所走的路径（direct / relay），已持久化；其余为 None
}
```

JSON 例：

```json
{"id":"ab12…ef:7","timestamp_ms":1794730797073,"hlc":117619477516976129,"author_name":"电脑","is_mine":false,
 "kind":"file","name":"a.bin","size":1234,"mime":"application/octet-stream","batch_id":null,"rel_path":null,
 "state":"downloading","bytes_done":512,"local_path":null,"error":null,"error_code":null,"path":"direct"}
{"id":"ab12…ef:8", …, "kind":"text","text":"你好"}
```

### 4.2 文件状态机（`FileState`）

| 状态 | 含义 | 之后可能 |
|---|---|---|
| `Local` | 本机是发送方，源文件有效 | `SourceUnavailable` |
| `Remote` | 未下载、未排队（超过自动下载上限，或被取消） | `Queued`（`download()`） |
| `Queued` | 已排队，等并发名额或首次连接 | `Downloading` / 各等待态 |
| `Downloading` | 正在收字节 | `Done` / 各等待态 / `Failed` |
| `WaitingDirect` | 策略要求等直连（`DirectOnly`，或用户选了"等直连"） | 路径变直连后自动 `Downloading` |
| `NeedRelayConfirm` | 等用户回答"是否走中转"（同时有 `RelayConfirmNeeded` 事件） | `confirm_relay` 后 `Downloading` 或 `WaitingDirect` |
| `WaitingPeer` | 没有任何在线成员持有该文件；自动重试 | 成员上线后自动继续 |
| `Done` | 完整收到且整文件 BLAKE3 校验通过，已改名到最终位置 | 文件被用户移走后再被请求时回到 `Remote` |
| `Failed` | 失败（`error_code` 说明原因），可 `download()` 重试。磁盘相关：`too_large`（超过 `max_file_size`）、`insufficient_space`（空间不足，见 11.7） | `Queued` |
| `SourceUnavailable` | 源文件在发送方被改动或删除 | `Queued`（`download()` 重试，其他成员可能有完整副本） |

`FileState::is_active()`：`Queued / Downloading / WaitingDirect / NeedRelayConfirm / WaitingPeer`，即后台有下载任务。

## 5. 方法

除特别说明外，错误都是 `ferrybeam_core::Error`，`err.code()` 给出第 7 节的机器可读码。
下面"错误"一栏只列该方法特有的；任何方法都可能返回 `Storage`、`Io`，关闭后可能返回 `Shutdown`。

### 5.1 本机信息

`fn device(&self) -> Result<DeviceInfo>`
本机 ID、名字、平台、当前使用的中转地址（未连上中转或 `Offline` 策略时为 `None`）、当前监听的直连地址。

`fn rename(&self, name: &str) -> Result<()>`
改本机名字（写一条 `DeviceInfo` 操作，随同步传播，其他设备收到后发 `CircleChanged`）。
错误：`InvalidArgument`（空名）、`TooLarge`（超过 128 字节）。

### 5.2 设备圈

`fn circle(&self) -> Result<Circle>`
圈 ID 与在册成员。每个成员的 `state` 是到它的同步连接当前的路径；`in_sync` 表示"本次连接上双方已互相补发完毕，
且对方已确认持有我的全部操作"。

`async fn wait_synced(&self, timeout: Duration) -> bool`
等到"至少连上一个成员，且所有已连上的成员都 `in_sync`"，或超时返回 `false`。命令行的一次性命令（发完文字就退出）
用它判断何时可以退出；没有其他成员或都离线时会等满超时。

`async fn remove_member(&self, id: DeviceId) -> Result<()>`
把设备移出圈（写 `MemberRemove` 操作，其中带着本机已核实的对方日志位置作为**截止点**）。立即生效：本机关闭与它的全部连接并拒绝
之后的连接；其他成员同步到这条操作后同样处理；被移除的设备得知后自动另起一个只有自己的新圈（见事件 `Error{removed_from_circle}`）。
**移除是终局的**：被移除的设备在截止点之后签的任何东西——文字、文件、拉新设备、移除别的设备——在全圈无效，
它拉进来的设备不会被任何成员承认。唯一的例外是它可以把**移除它的那台设备**一并带出圈（互相移除，两台都出圈），原因和处理办法见第 13 节。
截止点之内的内容保留在各设备的时间线上；移除不删除任何设备上的任何内容。`id` 是自己时等同 `leave_circle`。
错误：`NotMember`。

`async fn leave_circle(&self) -> Result<()>`
主动退出：写一条移除自己的操作并通知在线成员，然后本机另起单人新圈。本机时间线上已有的内容**全部保留**（自己写的和别人写的；
别人的未下载文件此后无处可下）。退出后本机签的任何操作在原来的圈里无效（包括拉新设备）。
只有自己时是空操作。约耗时 0.4 秒（等通知发出）。

### 5.3 配对

`fn create_pairing_ticket(&self) -> Result<String>`
生成票据 `ferrybeam:pair:<base64url>`，内含本机 ID、当前中转地址、最多 8 个直连地址（局域网地址优先）、16 字节一次性密钥、
过期时间（10 分钟）。同时作为文字和二维码展示。票据只在内存里，进程退出即失效；一次只保留最近 8 张；
用对一次即作废（即使随后被拒绝）；密钥连续错 5 次，所有未用票据作废。
**票据是机密，不要写日志。** 可用 `ferrybeam_core::ticket::PairingTicket::decode` 解析查看（其 `Debug` 输出已隐去密钥）。

`async fn join(&self, ticket: &str) -> Result<()>`
用票据加入对方的圈。连接对方 → 出示密钥和本机名字 / 平台 → **等待对方用户确认** → 收到圈快照 → 采用对方的圈。
成功返回时成员名单已更新，同步在后台开始。本机原有的单人圈被放弃，本机自己的时间线内容保留并同步到新圈。
错误：

| 错误 | 含义 |
|---|---|
| `InvalidTicket` | 字符串不是票据 |
| `TicketExpired` | 已过期（本地判断，或对方判断） |
| `InvalidArgument` | 这是本机自己生成的票据 |
| `AlreadyInCircle` | 本机已和别的设备同圈，需先 `leave_circle()` |
| `PairingUnreachable(原因)` | 用票据里的地址**连不上**对方（`Offline` 策略下票据的中转地址不会被使用） |
| `PairingInterrupted(原因)` | **已经连上**对方，但在配对完成前连接中断（对方退出、断网等）。本机没有任何改变，换一张新票据重试即可 |
| `TicketRefused` | 对方不认这张票据（密钥错、已用过、已作废） |
| `PairingRejected` | 对方用户点了拒绝 |
| `PairingTimeout` | 对方在 `pairing_response_timeout` 内没有回应 |
| `Protocol` | 对方返回的快照不合法（签名不对，或按快照里的成员操作求值后本机并不是成员） |

`fn pending_pairing_requests(&self) -> Vec<PairingRequestInfo>`
当前等待回答的加入请求（按 `request_id` 升序）。界面启动晚于 `PairingRequest` 事件时用它补读。

`fn respond_pairing(&self, request_id: u64, accept: bool) -> Result<()>`
回答加入请求。`accept = true`：写入 `MemberAdd` 操作并把快照（创始者、本圈全部成员操作、名字）发给对方，随后发 `CircleChanged`。
错误：`NotFound`（请求不存在、已回答、已超时或对方已断开）。
本方法在应答**发出之前**就返回；应答在后台送达，`shutdown()` 会等它（见 2.3）。

`async fn respond_pairing_wait(&self, request_id: u64, accept: bool) -> Result<()>`
同上，但等到应答的结果明确后才返回。`accept = true`：对方确认已采用本圈后返回 `Ok`（此时对方的成员名单已更新）；
对方断开或 10 秒内没有确认则返回 `PairingInterrupted`。`accept = false`：拒绝发出后返回 `Ok`。错误另有 `NotFound`。

**接受之后对方没确认会怎样**（`PairingInterrupted`，同时发 `error{pairing_interrupted}` 事件）：本机已经写入 `MemberAdd`，
成员名单里有对方；对方并不知道，仍在自己原来的圈里。后果仅限于：本机把它显示为离线成员并周期性尝试连接（对方因圈不同而拒绝），
时间线和其他成员不受影响，不会有任何内容发给它。恢复办法：再配对一次（新票据，对方 `join`）即可恢复正常；或 `remove_member` 撤销。

### 5.4 发送

`fn send_text(&self, text: &str) -> Result<ItemId>`
错误：`InvalidArgument`（空）、`TooLarge`（超过 1 MiB）。超过约 16 KB 的文字不会进离线信箱，只走直连同步。

`async fn send_files(&self, paths: Vec<PathBuf>) -> Result<Vec<ItemId>>`
每个文件产生一条 `File` 条目；目录递归展开（跳过符号链接和空目录），目录内文件带
`rel_path = "<目录名>/<子路径>/<文件名>"`。一次调用涉及多个文件或任何目录时，所有条目共用一个 `batch_id`。
**不复制文件**：只记录绝对路径、大小、修改时间，别的设备下载时才读取；届时文件若已改动或删除，条目变为 `SourceUnavailable`。
**会把每个文件完整读一遍**：内容的 BLAKE3 哈希写进签名的 `File` 操作，接收方不管从谁那里拿到字节都按它校验。所以本方法的耗时
与文件总大小成正比（本机固态盘上，命令行冒烟里 150 MiB 的文件从调用到对方下载完成共 0.6 秒；慢速存储上的大文件会明显更久），
期间条目还没有出现在时间线上；
进度通过 `send_preparing` 事件报告（第 6 节）。哈希期间文件被改动，表现为之后下载时 `SourceUnavailable` 或 `hash_mismatch`。
返回顺序：按参数顺序，目录内按深度优先（不保证稳定排序，请以 `rel_path` 为准）。
错误：`InvalidArgument`（路径不存在、不是文件或目录、路径不是合法 Unicode、空列表、目录里没有文件）、
`TooLarge`（一次超过 10 000 个文件）。

### 5.5 时间线

`fn timeline(&self, before: Option<ItemId>, limit: usize) -> Result<Vec<TimelineItem>>`
分页读，**新的在前**。`before = None` 从最新开始；翻页时传上一页最后一条的 `id`（不含该条）。`limit` 被限制在 1–500。
已删除的条目不返回。错误：`NotFound`（`before` 指向的条目不存在）。

`fn item(&self, id: ItemId) -> Result<Option<TimelineItem>>`
读单条；不存在或已删除返回 `None`。收到 `TimelineChanged { item: Some(id) }` 后用它刷新一条。

`fn delete(&self, item: ItemId) -> Result<()>`
对全圈删除一条（墓碑操作）。任何成员可删任何条目。正在进行的下载被取消并清掉 `.fbpart`；没有任务在跑但留着 `.fbpart` 的
（例如失败后保留的半截）同样清掉。已保存的文件和发送方的源文件不动。
错误：`NotFound`。

### 5.6 文件下载

`fn download(&self, item: ItemId) -> Result<()>`
开始或重试下载。立即返回，进度通过事件报告。已有任务在跑时是空操作。小于等于"自动下载上限"的文件在条目到达时已自动调用过。
来源：先找条目作者，作者不在线时依次询问其他在线成员是否持有完整文件。无论来源是谁，收完后都按**条目作者签名的内容哈希**校验，
不符即 `hash_mismatch`（转存方无法替换内容）。
保存位置：`<下载目录>/<rel_path 的各级目录>/<清洗后的文件名>`，重名自动加序号（`a (1).txt`），绝不覆盖已有文件。
开始前（含续传）先检查文件大小和下载目录所在卷的可用空间（11.7）：不满足时条目变为 `Failed`，`error_code` 为 `too_large` 或
`insufficient_space`，同时发一条带条目 ID 的 `error` 事件，并返回同一错误。自动下载走同一检查。
错误：`NotFound`（不是文件条目 / 已删除）、`InvalidState`（本机就是发送方；或已下载且文件仍在）、`TooLarge`、`InsufficientSpace`。

`fn cancel(&self, item: ItemId) -> Result<()>`
取消进行中或等待中的下载，删除 `.fbpart`，状态回到 `Remote`。没有任务在跑、但留有 `.fbpart` 的条目（例如 `Failed` /
`SourceUnavailable` 后保留的半截）也删除 `.fbpart` 并回到 `Remote`。其余情况是空操作。错误：`NotFound`。

`fn uploads(&self) -> Vec<Upload>`
本机此刻正在向其他设备提供的文件（每条传输流一项，按开始顺序）。可重读，变化由 `upload_progress` 事件通知。
Android 作为发送方时据此决定是否保持前台服务：列表非空就不要让进程被系统回收。

```rust
pub struct Upload { upload_id: u64, item: ItemId, peer: DeviceId, bytes_sent: u64, total: u64, path: ConnState }
pub enum UploadState { Sending, Done, Aborted }     // JSON：sending / done / aborted
```

`bytes_sent` 是文件内的位置（续传时从对方请求的偏移开始，不是本次发送的字节数）。

`fn confirm_relay(&self, item: ItemId, allow: bool) -> Result<()>`
回答 `RelayConfirmNeeded`。`true`：这个文件继续走中转；`false`：等直连（状态变 `WaitingDirect`，路径变直连后自动开始）。
回答按条目保存；取消下载会清除它。`DirectOnly` 策略下回答无效（始终等直连）；发送方是 `DirectOnly` 时回答同样无效（见 11.4）。错误：`NotFound`。

### 5.7 设置

`fn settings(&self) -> Settings`
`async fn set_settings(&self, settings: Settings) -> Result<()>`（整体替换；先 `settings()` 再改字段再写回）

| 字段 | 默认 | 说明 |
|---|---|---|
| `relay_policy` | `Default` | 见 11.4。立即作用于等待中和进行中的下载。 |
| `auto_download_limit` | 桌面 / 命令行 `None`（不限），手机 20 MiB | `Some(0)` = 全部手动。不论取值，`Tuning::max_file_size` 和可用空间检查（11.7）始终生效 |
| `download_dir` | `<data_dir>/downloads` | 必须是绝对路径，会被创建。只影响之后开始的下载。Android 传"下载/FerryBeam"的实际路径。 |
| `relay_url` | `None` | 自建中转地址；`None` 用默认中转 |
| `server_url` | 取自配置 | `ferrybeam-server` 地址（只写 `scheme://host[:port]`，不带路径）。`None` = 不使用服务端。改动后后台自动重新登记 |

改 `relay_url`，或在 `Offline` 与其他策略之间切换，会**重启网络端点**：所有连接断开后自动重连（会看到 `PeerState` 先 `offline`），
进行中的下载自动续传。从 `Offline` 切出且配置了服务端时，重启前先登记（最多等 `server_register_timeout`）。
错误：`InvalidArgument`（中转地址或服务端地址不合法、下载目录不是绝对路径）、`Io`（目录建不出来）、`Network`（重新绑定失败）。

### 5.8 事件与网络

`fn events(&self) -> EventStream`
每次调用得到一个独立的订阅，见第 6 节。

`async fn network_changed(&self)`
通知核心库"设备网络变了"。Android 上 iroh 无法自己感知网络切换，平台层应在连接变化回调里调用。
内部调用 iroh 的 `Endpoint::network_change()` 重新探测网络，并立即重试所有离线成员；配置了服务端时还会立即读一次信箱、
立即重试未完成的登记和待投递队列（不等退避）。随时可调，多调无害。

### 5.9 服务端：推送与信箱

`async fn set_push_token(&self, token: Option<String>) -> Result<()>`
保存（`None` 或空串 = 清除）本机推送令牌，并在后台重新登记（`PUT /v1/device` 带完整状态）。令牌**总是**被保存；
没有配置服务端（或用了自定义 `offline_delivery`）时返回 `Unsupported`，之后一旦设了 `server_url` 就会用上已保存的令牌。
`Offline` 策略下只保存，等策略允许访问服务端时再登记。错误：`InvalidArgument`（超过 4096 字节或含空白字符）、`Storage`、`Unsupported`。

`async fn handle_push(&self, payload: &str) -> Result<()>`
处理一条推送。`payload` 是 FCM `data` 映射转成的 JSON：`{"t":"mail"|"wake","from":"<64 位十六进制>","p":"<信封 Base64，可无>"}`
（即 `ferrybeam_api::types::PushPayload`）。依次：有内嵌信封就立即解开并应用（新条目马上出现在时间线）→ 立即拨号发送方 →
读信箱直到读空并逐页确认（await 到读完为止，受请求超时约束）。读信箱失败不算错误（后台会重试），解不开的信封跳过。
`Offline` 策略下只处理内嵌信封。错误：`InvalidArgument`（不是这个形状的 JSON）、`Unsupported`（没有配置服务端）。

`fn server_status(&self) -> ServerStatus`（新增）
内置服务端客户端的状态，见第 4 节。可用于界面上的"已连接服务端 / 待投递 N 条"提示。

`fn ingest_envelope(&self, envelope: &[u8]) -> Result<bool>`
解开一个发给本机的信箱信封（单个操作的版本 1，或多个操作的版本 2）并应用其中的操作，返回其中是否有新操作。
返回 `false` 也可能表示操作已收下、但还接不上作者的日志（等待前面的操作，见 11.3），补齐后自动生效并发事件。
重复、乱序、与直连同步交叉都安全。内置客户端读信箱时用的就是它；一般不需要直接调用。
错误：`Crypto`（不是发给本机的 / 被篡改 / 签名无效 / 版本未知）、`TooLarge`（超过 16 KB）、`NotMember`（没有一个操作能应用：作者不是成员，或作者已被移除且操作在截止点之后）。

## 6. 事件

```rust
let mut events = node.events();              // EventStream
while let Some(ev) = events.recv().await { … }   // 节点被销毁后返回 None；recv 可安全取消
events.try_recv() -> Option<Event>           // 不等待
events.into_stream() -> impl Stream<Item = Event> + Send + Unpin   // futures 兼容
```

- 广播语义：每个订阅者都收到订阅之后的全部事件；**不重放**订阅之前的事件。
- 订阅者落后超过 `event_capacity`（默认 1024）时收到一条 `Lagged { missed }`，此时应整体重读状态。
- 事件只是"该重读了"的提示加少量数据；权威状态永远在查询方法里。

| 事件（JSON `event` 字段） | 字段 | 触发时机 | 建议处理 |
|---|---|---|---|
| `timeline_changed` | `item: Option<ItemId>` | 条目新增（本机发的也触发）、被删除、文件状态变化。只涉及一条时带 `item`；批量变化（多条同时到达、换圈）为 `None`。 | 有 `item` → `item(id)`；否则重读 `timeline` |
| `circle_changed` | — | 成员加入、被移除、退出、改名、设备信息（平台 / 中转地址）更新；本机加入或离开某个圈。 | 重读 `circle()` 和 `device()` |
| `peer_state` | `device, state` | 到某成员的同步连接建立、断开、路径在直连与中转之间切换。从直连掉到中转要持续 3 秒才上报（更短的抖动不报）；升回直连和断开立即上报。 | 更新该设备的连接标记 |
| `send_preparing` | `send_id, files_done, files_total, bytes_done, bytes_total` | `send_files` 正在读文件算内容哈希（条目要等算完才出现）。每次调用：开始时一条，期间约每 0.2 秒一条，结束时一条（`bytes_done == bytes_total` 且 `files_done == files_total`）。`send_id` 区分并发的多次调用。调用失败时没有结束那一条。 | 显示"正在准备发送"进度；`send_files` 返回即结束 |
| `upload_progress` | `upload_id, item, peer, state, bytes_sent, total, path` | 本机向别的设备提供文件：开始时一条（`sending`），有字节流动时约每 0.5 秒一条，结束时一条（`done`：对方收完；`aborted`：连接中断、对方取消、源文件变了——对方可能稍后回来续传，届时是新的 `upload_id`）。 | 显示上传进度；配合 `uploads()` 决定是否保活 |
| `pairing_request` | `request_id, device, name, platform` | 有设备出示了有效票据，等待用户确认。 | 弹确认框 → `respond_pairing` |
| `transfer_progress` | `item, state, bytes_done, total, path` | 下载每次状态变化各一条；`Downloading` 期间约每 200 毫秒一条；完成时一条 `state = done`。`path` 是传输连接当前路径（`direct` / `relay`），没有连接时 `offline`；`done` 时是最后使用的路径。 | 更新进度条与"直连 / 中转"标记 |
| `relay_confirm_needed` | `item, size` | `Default` 策略下，大于等于阈值的文件要走中转（依据是接收方**或发送方**任一侧看到的路径，见 11.4）。路径在中转上**连续停留** `relay_grace`（默认 15 秒）之后才发；在那之前条目先显示 `waiting_direct`（等待超过 1 秒才显示），期间不收文件字节。每次进入该等待状态发一次（传输中途路径从直连掉到中转并持续超过 `relay_grace` 也会发）。 | 询问用户 → `confirm_relay` |
| `error` | `code, message, item: Option<ItemId>` | 后台失败：下载失败（带 `item`）、源文件不可用（发送方和接收方各自触发）、本机被移出设备圈（`removed_from_circle`）；本机接受的设备没有确认加入（`pairing_interrupted`，见 5.3）；离线投递被服务端拒绝（`mailbox_full`、`mailbox_forbidden`、`too_large`，`item` 是受影响的第一条文字 / 文件条目，`message` 里有接收方 ID 前 10 位；同一接收方同一原因只报一次，直到再次投递成功）。 | 按 `code` 显示本地化文案；`message` 是英文，仅供日志 |
| `lagged` | `missed` | 见上 | 重读全部状态 |

发送方的进度见 `upload_progress` 和 `uploads()`（接收方拉取，发送方被动提供字节，所以它是按"每条传输流"而不是按条目报告的）。

## 7. 错误码

`Error::code() -> ErrorCode`，`ErrorCode::as_str()` 是稳定的 snake_case 名字，界面按它做本地化；`Display` 文本是英文，只适合日志。

| code | 来源 | 含义 |
|---|---|---|
| `invalid_argument` | 调用 | 参数不合法（括号里带说明） |
| `invalid_ticket` | `join` | 票据字符串无法解析 |
| `ticket_expired` | `join` | 票据过期 |
| `ticket_refused` | `join` | 对方不认票据（密钥错 / 已用 / 已作废） |
| `pairing_rejected` | `join` | 对方用户拒绝 |
| `pairing_timeout` | `join` | 对方未在时限内回应 |
| `pairing_unreachable` | `join` | 连不上票据里的设备 |
| `pairing_interrupted` | `join`、`respond_pairing_wait`、事件 | 已连上，但配对完成前连接中断；或（发起方）被接受的设备没有确认加入 |
| `already_in_circle` | `join` | 本机已在多设备圈里 |
| `not_member` | 多处 | 设备不是成员 |
| `not_found` | 多处 | 条目 / 请求不存在 |
| `invalid_state` | 多处 | 当前状态不适用该操作 |
| `data_dir_locked` | `start` | 数据目录被另一个运行中的实例占用 |
| `too_large` | 发送 / `download` / 事件 / 条目 | 文字、名字、文件数量超限；文件超过 `Tuning::max_file_size`（条目 `Failed`）；事件里也表示服务端拒收了一个信封（该操作出队） |
| `source_unavailable` | 事件 / 条目 | 源文件被改动或删除 |
| `hash_mismatch` | 事件 / 条目 | 收到的文件与条目作者签名的内容哈希不符（自动重试一次后仍失败）。来源可能是损坏的，也可能是恶意的 |
| `insufficient_space` | `download`、事件 / 条目 | 下载目录所在卷的可用空间不够（要留出 11.7 的余量），或写入中途卷满了。`.fbpart` 已删除；腾出空间后 `download()` 重试 |
| `key_protector` | `start` | 密钥保护器包裹 / 解包失败，或密钥文件损坏 |
| `storage` | 任意 | 数据库错误；`start` 时也表示数据库是旧布局（需删除数据目录） |
| `io` | 任意 | 文件系统错误（无权限、下载目录不可写）；下载时磁盘满报 `insufficient_space` |
| `network` | 多处 | 绑定端口失败、连接失败 |
| `protocol` | 多处 | 对端发来不合法的数据 |
| `crypto` | 信封 | 解密或签名校验失败 |
| `unsupported` | `set_push_token` / `handle_push` | 没有配置服务端 |
| `shutdown` | 任意 | 节点已关闭 |
| `removed_from_circle` | 仅事件 | 本机被其他成员移出设备圈 |
| `no_source` | 预留 | 暂未使用 |
| `mailbox_full` | 仅事件 | 接收方的服务端信箱满了；这些操作留在队列里，10 分钟后再试（对方上线直连同步后自动出队） |
| `mailbox_forbidden` | 仅事件 | 服务端**持续**拒绝向该成员投递超过 `mailbox_refused_report_after`（默认 10 分钟）：对方未登记，或对方的 `allow` 里没有本机（例如本机已被移除而自己还不知道）。只报一次；队列不清，继续按退避重试 |

## 8. 密钥保护器

```rust
pub trait KeyProtector: Send + Sync + 'static {
    fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String>;    // 输入是 32 字节私钥
    fn unwrap(&self, wrapped: &[u8]) -> Result<Vec<u8>, String>; // 必须原样还原
}
```

- 核心库把 `wrap` 的输出加 4 字节魔数 `FBK1` 写入 `<data_dir>/identity.key`；启动时 `unwrap`。首次写入前会校验一次往返。
- 实现不得记录输入输出；必须可从任意线程调用；失败时返回的字符串会进入 `Error::KeyProtector`。
- `PlainKeyProtector`（默认，命令行端用）：不加密，依靠文件权限——Unix 上以 `0600` 创建；Windows 上用 `icacls` 去掉继承并只授予当前用户。
  先创建空的临时文件并收紧权限，成功后才写入密钥再改名；收紧失败时不写入，`start` 返回 `key_protector`。
  （判断依据是包裹结果里含有明文私钥；对真正加密的保护器，收紧失败只记警告。）
- 数据目录：Unix 上新建时为 `0700`（已存在的目录不改）。Windows 上目录继承父目录的权限；默认位置（`%APPDATA%` 下）只有本人可访问。
- 应用端应提供：Windows 用 DPAPI（`CryptProtectData`），Android 用 Keystore 包裹的 AES 密钥。这两个实现不在核心库里，
  放在桥接 crate（`app/rust`）或平台层。
- 换了保护器或 `identity.key` 损坏时 `start` 返回 `key_protector`，不会悄悄生成新身份。

## 9. 离线投递（服务端客户端）

核心库内置了基于 `ferrybeam-api`（`client` 特性）的服务端客户端，用设备自己的私钥签请求（不经过应用）。
**启用条件**：`server_url` 设置非空，且 `NodeConfig::offline_delivery` 为 `None`。**策略为 `Offline` 时不发任何请求**（推送令牌照样保存）。
`server_url` 为空时核心库的行为与没有服务端时完全一样，不发任何请求。

**登记**（`PUT /v1/device`，每次带完整状态：平台、推送令牌、`allow` = 圈内其他在册成员）：
启动时（见 2.1，最多等 3 秒，先于连中转）；成员加入 / 移除 / 换圈后；推送令牌变化后；`server_url` 变化后；读信箱或确认得到 `not_found` 后
（服务端丢了登记）。成员变化会立即唤醒后台任务去登记，不等下一次轮询。想要的状态与服务端上次接受的一样时不重复请求。
失败按 `server_retry_min`→`server_retry_max` 指数退避重试。`shutdown()` 时如果服务端还没有最新的登记（例如刚配对完就关闭），
先尝试发出，最多等 2 秒。
启动时没登记上的，之后登记成功会调一次 iroh 的 `Endpoint::network_change()` 并重拨所有成员。注意：iroh 1.4 的中转连接在被拒后按自己的
退避（10 毫秒起，最长 16 秒，带抖动，无次数上限）重连，`network_change()` 不会打断这个等待，所以**登记成功到连上官方中转最多约 16 秒**；
这段时间局域网直连照常。

**投递**：本机**自己写的**操作，对每个当时未连上的在册成员，若单个操作封装后不超过服务端给的信封上限（默认 16 KB），先写入数据库里的待发队列
（`outbox` 表），约 300 毫秒后把发给同一接收方的多个操作合并进尽量少的信封（每个不超过上限；单个操作用版本 1 信封，多个用版本 2，见 10.5）并投递。
- 成功：出队。对方之后通过直连同步拿到同一操作也不会重复（按 `(作者, 序号)` 去重）。
- 对方已经通过直连同步确认收到（会话里对方确认的版本向量覆盖了该操作）：出队，不再投递。对方当前连着时不投递，等确认。
- `rate_limited`：所有服务端请求暂停到 `Retry-After`（没有时 30 秒），之后继续。
- 网络错误、5xx、超时：留在队列，按退避重试；`network_changed()` 立即重试。进程重启后队列还在。
- `mailbox_full`：该接收方暂停 10 分钟，发一次 `mailbox_full` 事件。
- `forbidden` / `not_found`（接收方）：最常见的原因是对方刚配对 / 成员刚变化、还没重新登记（例如手机配对完马上进了后台）。
  **不清队列**，对该接收方按 30 秒起、翻倍、封顶 5 分钟（同时不超过 `server_retry_max`）的退避持续重试，直到投递成功、对方直连确认、
  对方不再是成员或条目超过 7 天。持续被拒超过 `mailbox_refused_report_after`（10 分钟）才发一次 `mailbox_forbidden` 事件，之后照样重试。
- `too_large`：多操作的信封则把本地信封上限减半后重打包；单个操作则出队并发 `too_large` 事件。
- 队列条目超过 7 天（服务端信箱的保存期）、接收方不再是成员时出队。
- 不能装进信封的操作（例如超过约 16 KB 的文字）不走信箱，改为唤醒对方。
- 主动退出设备圈（`leave_circle`）时的那条退出操作直接投递一次，不进队列。

**取信**：启动后（登记成功后立即）、`handle_push`、`network_changed()` 后，以及运行期间每 `mailbox_poll_interval`（默认 60 秒）读一次。
每页 100 个，逐个 `ingest_envelope`，每页处理完 `ack` 到最后一个 id，`more` 为真就继续。解不开、验签失败、作者不是成员、Base64 错误的信封
**跳过并一并确认掉**，不会卡住后面的；只有本地数据库 / 磁盘错误会停下（不确认，稍后重读）。

**唤醒**（`POST /v1/wake/{对方}`）：本机开始下载一个文件而作者离线时（手动 `download` 或自动下载），以及有装不进信封的操作要给离线成员时。
请求先等 5 秒，期间对方连上了就不唤醒；同一设备两次唤醒至少间隔 `wake_interval`（120 秒）；全局每分钟最多 5 次（服务端限 6 次）；
唤醒被限速时只暂停唤醒，不影响信箱。唤醒只对登记了推送令牌的设备（Android）有实际效果。

**推送**：服务端在信封存入后给接收方发 `mail` 推送，信封不超过 2250 字节时内嵌在推送里；应用收到后调 `handle_push`（5.9）。

**仍然可以自定义**：

```rust
pub trait OfflineDelivery: Send + Sync + Debug + 'static {
    fn deliver(&self, recipient: DeviceId, envelope: Vec<u8>) -> DeliveryFuture<'_, ()>;
    fn wake(&self, recipient: DeviceId) -> DeliveryFuture<'_, ()>;
    fn fetch(&self, limit: u32) -> DeliveryFuture<'_, (Vec<MailboxMessage>, bool)>;
    fn ack(&self, up_to_id: u64) -> DeliveryFuture<'_, ()>;
    fn register(&self, allow: Vec<DeviceId>, push_token: Option<String>) -> DeliveryFuture<'_, ()>;
}
```

`NodeConfig::offline_delivery = Some(..)` 时内置客户端完全不启用，核心库只按第一阶段的方式调用 `deliver`（每个新操作对每个离线成员立即一次，
30 秒超时，不重试，不合并）。这条路径只给测试和实验用；内置客户端没有通过这个接口实现，因为 `DeliveryError` 表达不了 `Retry-After`
等信息，而改它会破坏现有接口。

## 10. 线上协议摘要（写协议测试工具时用）

三个 ALPN，常量在 crate 根：`ALPN_PAIR = "ferrybeam/pair/1"`、`ALPN_SYNC = "ferrybeam/sync/1"`、`ALPN_XFER = "ferrybeam/xfer/1"`。
帧格式：4 字节大端长度 + 一条 Protobuf 消息（`ferrybeam_core::proto` 里的类型，字段号是线上契约，只增不改）。
帧长上限：配对 256 KiB、同步 8 MiB、传输控制帧 4 KiB。

### 10.1 操作

`SignedOp { payload, signature }`，`payload` 是编码后的 `OpPayload { author(32), seq, timestamp, prev(32), body }`，
签名是作者对 `"ferrybeam/op/2\0" || payload` 的 Ed25519 签名；操作的哈希是 `BLAKE3("ferrybeam/op-hash/1\0" || payload)`。
`prev` 是同一作者上一条操作的哈希（`seq = 1` 时全零），所以每个作者的日志是一条哈希链。保存和转发时原样保留 `payload` 字节。
`body` 七种：`Text`、`File{…, blake3(32)}`、`Delete`、`MemberAdd{circle_id, device, name, platform, auth(32)}`、
`MemberRemove{circle_id, device, auth(32), tags[](32), cutoff_seq, cutoff_hash(32)}`、`DeviceInfo{name, platform, relay_url}`、
`MemberAck{circle_id, seen[]{author, seq}}`（含义见第 13 节）。不认识或超限的 `body` 照常保存和转发，但没有本地效果。

接收规则：一条操作只有**接在本机已核实的该作者日志末尾**（`seq = 已有长度 + 1` 且 `prev = 末尾哈希`）才生效。接不上的先进等待区
（没有任何效果；每个作者最多 4096 条、合计 32 MiB，满了就丢弃，之后由同步补齐），前面的补齐后按顺序生效。
被移除作者的操作另有规则，见 13.2。

### 10.2 配对

加入方开一条双向流，发 `PairRequest{secret, name, platform}`（发起方最多读 4 KiB）；发起方回
`PairResponse{status, circle_id, members[], add_op, founder(32), membership[], acks[]}`，
`status`：`Accepted=1 / Rejected=2 / Refused=3 / Expired=4 / Timeout=5`。
发起方的防护：同时处理的配对连接最多 16 条，多出的直接关闭。错的密钥按票据计数：密钥前 4 字节与某张票据相同（针对这张票据的猜测）
才计入该票据，满 `pairing_max_failures`（5）次作废；与任何票据都对不上的猜测不作废任何票据，而记在来源设备上，
同一设备 10 分钟内 5 次后在窗口剩余时间内一律回 `Refused`（即使密钥正确）。回 `Refused` 前停 0.5 秒。
`membership` 是发起方所知的本圈全部成员操作（含刚写的那条 `MemberAdd`），`acks` 是它记录的确认（`AckEntry{author, seq, target, target_seq}`）。
加入方逐条验签后**自己求值**得出成员名单，结果里没有本机就以 `Protocol` 失败；`members[]` 只用来取名字、平台和中转地址。
加入方信任发起方"这些成员操作确实在各自作者的日志上"——它正是通过这台设备加入的；之后同步到各作者的日志时再逐条核实。

### 10.3 同步

拨号方开一条双向流。双方各发 `SyncFrame::Hello{circle_id, vv[], proof?, instance, removals[]}`（鉴权前读取，上限 320 KiB；
合法 Hello 最大约 270 KiB：4096 条 `vv` + 32 条带 64 个标签的移除 + 一条 `MemberAdd`）：`vv` 是每个作者"已核实日志的长度"，
`proof` 是把自己加进圈的那条 `MemberAdd`，`removals` 是自己签过的全部 `MemberRemove`（最多取 32 条）。接受方的判定：

1. 圈不同 → `Reject{CircleMismatch}`；若本机曾退出对方的圈，附上那条退出操作。
2. 在本机看来对方已被移除、而它带来了自己签的移除 → 先收下这些移除（可能构成互相移除，本机可能因此出圈）再判定。
3. 对方是成员 → 接受。
4. 对方不是成员，但它出示的 `MemberAdd` 由一个在册成员签署、且位于本机尚未同步到的那段日志上 → 进入**只收不发**的会话：
   收对方发来的操作（都是签名并成链的，谁送来都一样）并回 `Have`，一旦对方被承认为成员就以关闭码 6（稍后重连）结束，对方立即重连；
   始终没被承认则在 60 秒后（或收满 64 MiB 后）按非成员关闭。
5. 其余 → `Reject{NotMember, proofs[]}`，`proofs` 是说明原因的 `MemberRemove`（可能多条）。

收到 `Reject`：其中若有一条**在本机看来仍在册的成员**签的、针对本机的移除，本机立即按"已被移除"处理（另起单人圈）；
其余操作照常按规则接收。握手之后双方各自：按作者把对方缺的操作按日志顺序发过去（被移除作者只发到截止点），反向移除（13.2）
随成员类操作一起发；（`Ops{ops[], backlog_done, vv[]}`，补发结束的那一帧 `backlog_done = true`），然后实时转发新操作。
收到 `Ops` 后回 `Have{vv[]}`；`Have{resync: true}` 请求对方按该向量重发。

同一对设备间出现两条连接时的规则（`instance` 是 16 字节，节点每次启动随机生成）：

1. 新连接的 `instance` 与现有会话记录的不同 → 对方重启过，现有会话是残留，直接换成新连接。
2. 否则保留"ID 较小的一方拨出"的那条；拨号方相同时新的取代旧的。
3. 按第 2 条新连接本该被拒绝时，先在旧会话上发 `Ping{nonce}`：2 秒内旧会话上收到任何帧（对方应回 `Pong{nonce}`）才拒绝新连接
   （关闭码 2）；否则认定旧会话已死，换成新连接。这样对端崩溃重启或切换网络后不必等 QUIC 空闲超时（约 30 秒）。

收到 `Ping` 必须回 `Pong`；不认识的帧类型忽略。
关闭码：`0` 正常、`1` 不是成员、`2` 重复连接、`3` 协议错误、`4` 已被移除、`6` 刚被承认为成员，请重连。

### 10.4 文件传输

接收方每个文件开一条双向流：

```
→ XferRequest{author, seq, offset, policy, relay_ok}
← XferHeader{status, size, path}
← 数据帧若干： 1 字节路径标记（1 = 直连，2 = 中转） + 4 字节大端长度 + 字节
← 1 字节 0（数据结束）
← XferTrailer{blake3(32), status}
```

`policy` 是接收方自己的策略（`Default=0 / DirectOnly=1`，不认识的值按 `DirectOnly`），`relay_ok` 表示接收方用户已同意这个文件走中转。
`XferHeader.status`：`Ok=1 / NotFound=2 / SourceUnavailable=3 / BadOffset=4 / Busy=5 / WaitDirect=6 / NeedConfirm=7`；
`path` 是发送方作答时所在的路径（`Unknown=0 / Direct=1 / Relay=2`）。`WaitDirect` / `NeedConfirm` 表示发送方按中转策略不发（11.4），
此时没有数据帧；传输中途停下时，数据以 0 字节结束，`XferTrailer.status` 给出同样两个原因之一（`blake3` 为空），接收方保留已收到的部分稍后再问。
正常结束时 `XferTrailer.status = Ok`。没有内容哈希的文件条目（不合规的 `File` 操作）一律回 `NotFound`。
同一连接上可并发多条流（服务方每连接最多 16 条，超出回 `Busy`）。

### 10.5 信封

`0x01 || 一次性 X25519 公钥(32) || ChaCha20-Poly1305 密文`；明文是 `SignedOp`。
版本 2（一次装多个操作）：首字节 `0x02`，明文是 `OpBatch { repeated SignedOp ops = 1 }`，密钥派生上下文改为 `"ferrybeam envelope v2 key"`、
附加数据前缀改为 `"ferrybeam envelope v2"`，其余相同；最多 1024 个操作，任一操作验签失败则整个信封作废。
函数：`envelope::{seal, seal_batch, sealed_len, open, open_all}`（`open` 只认版本 1，`open_all` 两种都认）。
接收方 X25519 公钥由其 Ed25519 公钥换算；密钥 = `BLAKE3-derive-key("ferrybeam envelope v1 key", 共享密钥 || 一次性公钥 || 接收方 Ed25519 公钥)`；
nonce 全零（每个信封的密钥都是新的）；附加数据 = `"ferrybeam envelope v1" || 接收方 Ed25519 公钥`。总长不超过 16 384 字节。

## 11. 限制与行为细节

### 11.1 上限

文字 1 MiB；文件名 1024 字节（落盘时截到 200 字节并保留扩展名）；相对路径 4096 字节、目录深度 32；设备名 128 字节；
一次发送 10 000 个文件；时间线一页 500 条；并发下载 4 个；未回答的加入请求 8 个；同时处理的配对连接 16 条；
单个文件 `Tuning::max_file_size`（64 GiB）；每对设备保留的反向移除 4 条。
等待区（接不上日志的操作：作者未知、中间有缺口、被移除作者的待核实部分）：每个作者 4096 条、合计 32 MiB（按载荷字节计）。
满了时先丢弃"最久没有新操作进来"的那个作者的全部等待操作，直到放得下（丢掉的之后同步时会再发来）；本作者已有 4096 条时新的不收。
每个来源设备 10 分钟内最多往等待区新放 16 MiB（合计上限的一半），超出则关闭与它的会话（关闭码 3）。用量由触发器维护的统计表给出，
每次检查是一次查表，不随等待区大小增长；每帧只尝试接上"下一条"，不会把整个等待区重新处理一遍。

### 11.2 来自对端的输入

- 文件名：去掉路径部分，替换控制字符和 `< > : " / \ | ? *` 以及 Unicode 方向控制符 / 斜杠形近字符，去掉首尾空格和结尾的点，
  `.` `..` 和空名变成 `file`，Windows 保留名（`CON`、`NUL`、`COM1`…、带上标数字的 `COM¹`–`COM³`、`LPT¹`–`LPT³`，含带扩展名的）加前缀 `_`。
- `rel_path`：丢弃空段、`.` 和 `..`，每一段按文件名规则清洗；写入前再做一次"必须在下载目录内"的检查。
- 所有帧先检查长度，并随实际到达的字节分段分配（每段 64 KiB），不按对端声明的长度预分配；操作先验签名、再看能否接上作者的日志、作者是否成员（被移除作者只认能从截止点哈希倒推核实的部分）。
- 日志（`tracing`）里只出现设备 ID 前 10 位、条目 ID、状态和错误原因；不含私钥、票据密钥、消息正文、文件内容。
  文件名和路径只会出现在返回给调用者的错误里。核心库不安装日志订阅者，由宿主程序决定输出到哪里。
  依赖库里有会刷屏的日志：设备完全没有网络时，mDNS 实现（`swarm_discovery`）每次发不出公告都记一条 WARN（每秒数条）。
  这些日志不是核心库产生的，核心库改不了它们的级别；请在宿主的日志过滤里加上 `ferrybeam_core::QUIET_LOG_DIRECTIVES`
  （目前是 `"swarm_discovery=error"`，`tracing_subscriber::EnvFilter` 语法），例如 `EnvFilter::new(format!("info,{}", QUIET_LOG_DIRECTIVES))`。

### 11.3 成员与时间线的一致性

- 操作可以重复、乱序到达（直连或信箱），结果相同。**接不上作者日志末尾的操作在补齐之前不可见**（10.1）：例如信箱里先到了第 7 条、
  第 6 条还没到，第 7 条要等第 6 条（从信箱或同步）到了才出现在时间线上。这是为了让"作者日志的某个位置"能唯一确定它之前的全部内容（第 13 节）。
- 同一毫秒内不同设备写的条目没有"天然顺序"，但所有设备看到的顺序一致（按 `(hlc, author, seq)`）。时间戳只用于排序，**不参与**成员判定。
- 成员名单是成员操作集合的纯函数（第 13 节）：持有相同成员操作的设备得出相同的名单，与到达顺序无关；`MemberAdd` / `MemberRemove`
  绑定 `circle_id`，别的圈的成员操作不会影响本圈。
- 删除数据库但保留 `identity.key` 会导致本机序号从 1 重新开始、与其他设备手里的旧日志对不上（新操作在别的设备上永远接不上）——
  要重置请删除整个数据目录并重新配对。

### 11.4 中转策略的精确行为

文件字节实际走的是**发送方选中的那条路径**，而一条连接的两端看到的路径可以不同（一端认为是直连，另一端还在中转上）。所以策略由
发送方按**自己看到的路径**执行，并且同时执行接收方的策略（接收方在请求里声明，见 10.4）；接收方另外按自己看到的路径再把一道关。
对每一块数据（256 KiB）检查一次，传输中途路径变化立即生效。

发送方的判定（路径是中转时；路径是直连时永远放行）：

| 双方策略 | 发送方行为 |
|---|---|
| 任一方是 `DirectOnly`（或 `Offline`） | 不发文件字节，回 `WaitDirect` |
| 双方都是 `Default`，文件小于阈值（20 MiB） | 直接发 |
| 双方都是 `Default`，文件大于等于阈值 | 请求里带 `relay_ok`（接收方用户已同意）才发，否则回 `NeedConfirm` |

接收方的判定（按自己看到的路径，与以前相同）：`DirectOnly` 下路径是中转就不读；`Default` 下大文件未经同意就不读；`Offline` 下不配置中转。

- 发送方准备回 `WaitDirect` / `NeedConfirm` 之前先等最多 2 秒，看路径是否离开中转（新连接通常先落在中转上、片刻后升级为直连），
  避免无谓的往返。接收方得到这两种回答后保留 `.fbpart`，每 1.5 秒（或本机路径 / 设置一变）重问一次。
- 界面表现不变：等待超过 1 秒条目显示 `WaitingDirect`；`Default` 下大文件在中转上**连续**等了 `relay_grace`（默认 15 秒）才发
  `RelayConfirmNeeded`，用户同意后下一次请求带 `relay_ok`。不管是哪一侧看到中转，表现相同。
- `TransferProgress.path` 现在取发送方随每块数据报告的路径（文件字节实际走的路径），不再是接收方自己的观察。
- 文字和成员等小操作的同步在 `Default` / `DirectOnly` 下都可以走中转。
- 这段等待不放宽任何策略：任一方是 `DirectOnly` 时，文件字节只在**发送方**选中的路径是直连时才发出，判断不做任何稳定化处理。
  上报给界面的连接状态（`peer_state` / `Member.state`）另有 3 秒的降级确认延迟，只影响显示。
- 判断依据是 iroh `Connection::paths()` 里被选中的路径；没有选中路径时按中转处理（保守）。
- 边界：`relay_ok` 和 `policy` 是接收方的声明。恶意的接收方可以谎称用户已同意，从而让 `Default` 的发送方把大文件经中转发给它
  （数据仍是端到端加密的，中转看不到内容）；发送方自己的 `DirectOnly` 不受对方声明影响。

### 11.5 连接

- 对每个成员维持一条长期的同步连接（断开后 0.5 秒起指数退避到 30 秒重拨；mDNS 发现对方或 `network_changed()` 时立即重拨）。
- 文件传输用按需建立的另一条连接，空闲 30 秒后关闭。
- 拨号地址来源：对方 `DeviceInfo` 里的中转地址（非 `Offline` 时）、记住的最近 8 个直连地址、票据里的地址、mDNS（服务名 `ferrybeam`）。
- 本机使用的中转地址变化时自动写一条 `DeviceInfo` 操作；重启后中转没变就不写（有测试）。
  用 iroh 公共中转时，每次启动选中的"最近中转"可能不同，那时会多一条 `DeviceInfo`。
- 对端进程崩溃后立即重启、或对端换了网络：新连接到达时按 10.3 的规则立即（至多 2 秒探测）接管，不等旧连接超时。

### 11.6 续传

`.fbpart` 与最终文件同目录同名加后缀。续传偏移取 `.fbpart` 的实际长度（不依赖数据库里的进度），已有部分会重新参与整文件哈希。
校验失败：清空重下一次，再失败则 `Failed{hash_mismatch}`。

### 11.7 磁盘空间

- 单个文件超过 `Tuning::max_file_size`（默认 64 GiB）：不下载，条目 `Failed{too_large}`。
- 开始下载（含续传、含自动下载）前：需要的字节数（文件大小减去已有的 `.fbpart`）加上余量必须不超过下载目录所在卷的可用空间。
  余量 = `min(Tuning::min_free_space, 卷容量 / 10)`，即默认 1 GiB，小卷（如 8 GB 的存储卡）按 1/10。不满足时
  `Failed{insufficient_space}`，已有的 `.fbpart` 保留（腾出空间后可续传）。每次真正开始收数据前再查一次。
- 写入过程中每秒查一次：可用空间低于余量的一半（别的程序或别的下载也在写）就停下；写入时系统报磁盘满（`ENOSPC` / `EDQUOT` /
  `ERROR_DISK_FULL`）同样停下。这两种情况条目 `Failed{insufficient_space}`，**删除 `.fbpart`** 把空间还回去。
- 可用空间：Windows 用 `GetDiskFreeSpaceExW`，Linux / Android 用 `statvfs`（`f_bavail`，即本用户可用的部分）。查不到时不拦。
- `.fbpart` 清理：取消、条目被删除时删除（无论有没有任务在跑）；启动时删除 `stale_part_after`（默认 7 天）内没有变化的
  `.fbpart`，对应下载若仍需要则从头开始。

## 12. 用法示例与绑定建议

### 12.1 最小示例（Rust）

示例另需 `serde_json` 和 tokio 的 `signal` 特性。

```rust
use std::time::Duration;
use ferrybeam_core::{Event, Node, NodeConfig, Platform};

#[tokio::main]
async fn main() -> ferrybeam_core::Result<()> {
    let node = Node::start(NodeConfig::new("./fb-data", "my-pc", Platform::Cli)).await?;
    let mut events = node.events();           // 先订阅，再读状态
    println!("我是 {}", node.device()?.id);

    // 作为发起方：生成票据并自动接受第一个请求
    println!("{}", node.create_pairing_ticket()?);
    // 作为加入方则是：node.join("ferrybeam:pair:…").await?;

    let id = node.send_text("hello")?;
    println!("已发送 {id}");

    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(Event::PairingRequest { request_id, name, .. }) => {
                    println!("{name} 请求加入");
                    node.respond_pairing(request_id, true)?;
                }
                Some(Event::TimelineChanged { item: Some(id) }) => {
                    if let Some(item) = node.item(id)? { println!("{}", serde_json::to_string(&item).unwrap()); }
                }
                Some(Event::RelayConfirmNeeded { item, .. }) => node.confirm_relay(item, true)?,
                Some(other) => println!("{}", serde_json::to_string(&other).unwrap()),
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    node.wait_synced(Duration::from_secs(5)).await;
    node.shutdown().await;
    Ok(())
}
```

### 12.2 命令行端的建议映射

| 命令 | 调用 |
|---|---|
| `init [--name]` | `Node::is_initialized` 检查后 `Node::start`，打印 `device()` |
| `info` | `device()` + `circle().id` + `settings()` |
| `ticket` / `pair` | `create_pairing_ticket()`，然后保持运行等 `PairingRequest`（票据只在本进程存活期间有效） |
| `join <ticket>` | `join()`，成功后 `wait_synced` |
| `confirm <id> [--reject]` | `pending_pairing_requests()` / `respond_pairing()`（只能在持有该节点的进程里，见下） |
| `devices` | `circle()` |
| `text <内容>` | `send_text()` 后 `wait_synced(几秒)` 再退出 |
| `send <路径…>` | `send_files()`；发送方必须保持在线直到对方下载完，所以要么常驻，要么等待 |
| `timeline [--limit] [--before]` | `timeline()` |
| `download / cancel / delete / confirm-relay` | 同名方法；`download` 后等 `TransferProgress{state: done}` |
| `policy <default\|direct-only\|offline>`、`set …` | `settings()` → 改 → `set_settings()` |
| `rename / remove / leave` | 同名方法 |
| `run` | 常驻：循环打印 `events()` |

要点：一个数据目录只能有一个进程持有节点（第二个进程 `start` 会得到 `data_dir_locked`）。因此"常驻进程 + 另开终端发命令"
需要命令行端自己做进程间通道（例如常驻进程监听本机回环端口，其余命令转发给它；没有常驻进程时才自己起一个临时节点）。
`--data-dir` 直接对应 `NodeConfig::data_dir`；同机多实例互不影响（各自的端口记在各自的数据库里）。
同机测试建议给每个实例 `enable_mdns = true`（默认）即可；要完全不碰外网，用 `initial_relay_policy = Some(RelayPolicy::Offline)`。

### 12.3 Dart / flutter_rust_bridge 绑定的建议

- 桥接 crate 里用 `Node::start_shared(config).await` 拿 `Arc<Node>`，存成 FRB 的不透明对象或进程级静态量；
  Kotlin 侧（前台服务、FCM 回调）用 `Node::start_shared_blocking` 拿同一个实例。
- 事件：桥接层起一个任务 `while let Some(ev) = events.recv().await { sink.add(ev) }`，把 `Event` 映射成 Dart 的 sealed class。
  `Lagged` 映射成"全量刷新"。
- `FerryBeamBackend` 的方法与第 5 节一一对应；同步方法在 FRB 里声明成普通（会在 FRB 线程池执行）或 `async` 都可以。
- 本地化：`Error::code().as_str()`、`Event::Error.code`、`FileItem.error_code` 都是同一套稳定的码。
- Android：网络切换回调里调 `network_changed()`；申请组播锁后 mDNS 才能工作；`download_dir` 设为公共下载目录下的 `FerryBeam`。
- Android 推送：拿到 FCM 令牌时（首次启动、`onNewToken`）调 `set_push_token(Some(令牌))`；用户关闭推送或注销时调 `set_push_token(None)`。
  `onMessageReceived` 里先 `start_shared_blocking` 拿到节点，再把 `RemoteMessage.data`（字符串映射）转成 JSON 对象原样传给 `handle_push`，
  在 FCM 给的约 10 秒处理时间内 `block_on` 等它返回（或交给前台服务 / WorkManager）。`handle_push` 不需要应用先判断 `t`。
- 服务端地址写进 `NodeConfig::server_url`（首次启动的默认值）或通过 `set_settings` 改；应用自己不需要碰 `ferrybeam-api`。
- 密钥保护器由桥接层实现后放进 `NodeConfig::key_protector`。

## 13. 成员模型：谁算成员，移除为什么是终局的

实现：`src/membership.rs`（纯函数 `evaluate`，不碰数据库和网络）、`src/store.rs`（日志的接收规则）、`src/sync.rs`（握手时的交换）。

### 13.1 规则

1. **每个作者的日志是哈希链**（10.1）。一条操作只有接在本机已核实的该作者日志末尾才生效。于是"某作者日志的第 n 条及其哈希"
   唯一确定了它之前的全部内容：作者事后不能在中间插入、改写或补写。
2. **创始者与准入标签**。圈有一个创始者（建圈的设备）。其他成员都经由一条成员签的 `MemberAdd` 加入，这条操作的哈希就是该成员的
   **准入标签**；创始者的标签由圈 ID 和创始者 ID 派生。每条成员操作都写明作者凭哪个标签行事（`auth`）。
3. **移除带截止点**。`MemberRemove` 写明目标、被撤销的标签，以及**截止点** `(cutoff_seq, cutoff_hash)`：移除者当时已核实的目标日志位置。
   目标在截止点之后签的一切无效。主动退出是移除自己，截止点就是这条操作本身。
   判定只用序号和哈希，**不使用时间戳**，也不使用任何目标可以事后挑选的值。
4. **有效性**。作者 X 凭标签 u、在自己日志第 s 条签的成员操作有效，当且仅当：u 是指向 X 的有效标签（创始标签，或一条有效 `MemberAdd`
   的哈希）；并且不存在一条撤销 u、截止点小于 s 的有效移除。成员 = 至少还有一个未被撤销的有效标签的设备。
5. **移除不能装作知道得更少**。移除的截止点不得早于移除者此前已经承认见过的目标操作。"承认"有两个来源：移除者自己日志里的 `MemberAck`
   （每台设备收到别人的成员操作后自动在自己日志里记一条"我已见到谁的第几条"）；以及移除者自己的准入链上由目标签的 `MemberAdd`。
   违反的移除无效。所以被移除的设备不能用倒填的移除去作废别人早先做过的事。自己加自己的 `MemberAdd` 无效。
6. **互相移除，两台都出圈**。两条移除各自落在对方截止点之后（A 移除 B；B 声称没看到，移除 A）时，"两人同时互相移除"与
   "被移除者的报复"在密码学上无法区分，规则是两条都有效。除此之外，被移除的设备移除不了任何别的设备，也加不了任何设备。
   一般地：有效性的依赖成环时，环里的移除全部有效，环里的 `MemberAdd` 全部无效。
7. **重新加入得到新标签**。设备在圈外期间签的操作凭的是旧标签，不会因为之后重新加入而变得有效。
8. `evaluate` 是成员操作**集合**的纯函数：持有相同集合的设备算出相同的名单，与到达顺序无关（单元测试对每个场景做全排列或随机乱序比对）。

### 13.2 被移除设备的日志

- **截止点之内**：只接受能从截止点哈希**倒推核实**的操作。若本机先前持有的该设备日志与截止点对不上（它给不同成员看了不同的日志），
  以移除者截下的那一条为准，本机不同的那一段被替换（日志里记一条警告）。
- **截止点之后**：得知移除之后不再接受、不保存、不转发。唯一的例外是它签的移除操作会作为"反向移除"留下（每对设备最多 4 条，
  取截止点最小的，各设备的取舍一致），只供第 6 条的判定用。握手时双方交换各自签过的移除（10.3），所以互相移除的两半一定会在所有设备上汇合。
- **移除不删除任何内容**：被移除设备截止点之内的条目留在各设备的时间线上；本机被移除或主动退出后，本机已有的时间线全部保留。
  某台设备在得知移除**之前**已经收下的、截止点之后的那几条（文字、文件、删除），在这台设备上保持原样，但不计入版本向量、不再转发给别人，
  其中的成员操作不算数。也就是说：截止点决定"什么算数、什么还会被接受和传播"，不回头改动已经显示的内容。
  这是有意的取舍——以前"被移除就清掉它的历史"正是可以被伪造的移除利用的地方；若改成"隐藏截止点之后的内容"，
  反向移除（第 6 条）就能把移除者近期写的内容从所有设备上藏掉。

### 13.3 保证

前提：攻击者拿到的是**已被移除（或已退出）设备**的私钥。那么对所有诚实设备：

- 它在截止点之后签的 `MemberAdd` 无效：拉进来的新身份不被任何设备当作成员，连不上同步，也拿不到任何内容。
- 已经得知移除的设备不再接受它在截止点之后签的文字 / 文件 / 删除，也不会把这些转给别人。
- 它签的移除，除了针对"移除它的那台设备"的那一种（第 6 条）以外全部无效；倒填时间戳、伪造截止点都不能让任何设备删除历史。
- 持有相同成员操作的诚实设备，成员名单相同、每个被移除设备的截止点相同；不会出现"B 认为 A 出圈、A 认为 M 出圈"的分叉。
  在册成员写的内容、被移除设备截止点之内的内容，在所有设备上最终相同。
- 别的圈的成员操作、设备在别的圈里签的操作，对本圈没有影响。

### 13.4 不保证（已知限制，界面和使用说明需要知道）

1. **被移除的设备可以把移除它的那台设备带出圈**（第 6 条）。两台设备的圈里，这等于两边各自成了单人圈，时间线都还在；
   三台以上时，执行移除的那台需要用圈里另一台设备的新票据重新配对。它带不走别的设备。
2. **连带作废**。被带出圈的那台设备 A 在"被移除设备最后一次承认 A 的日志"之后做的成员操作，会随反向移除的截止点一起作废：
   A 在那之后新拉进来的设备需要重新配对；A 在那之后对**另一台**设备的移除也会失效（如果两台设备同时失窃，A 先后移除它们，
   其中一台反向移除 A 时可以把截止点选在 A 的两次移除之间，使另一台留在圈里——剩下的成员再移除一次即可，
   测试 `known_limit_accomplice_survives_a_later_removal`）。它**不能**作废自己已经承认过的更早的操作。
3. **尚未得知移除的设备**在得知之前仍把被移除设备当成员：继续与它同步，并接受它签的操作。这段时间里它签的移除可以让这台
   不知情的设备以为自己被移出（它另起单人圈，需要重新配对）；它签的其他操作在该设备得知移除后失效。移除操作经直连和信箱传播，
   在线设备通常在几秒内得知。
4. **仍是成员的设备被攻破**不在本模型的防护之内：成员可以移除任何人、拉任何设备进来，也可以给不同成员看不同的日志
   （其他设备各自接受先到的那一版，直到它被移除时统一到移除者截下的那一版）。被攻破设备**在被移除之前**拉进来的设备仍是成员，需要逐个移除。
5. **截止点之后的尾巴各设备可能不同**（13.2）：被移除设备在截止点之后、移除传到某台设备之前送达那台设备的条目，只留在那台设备上
   （包括它在这段时间里签的删除：被删的条目只在那台设备上消失）。截止点之内的部分，没收到的设备会在同步时从持有者那里补齐。
6. 加入方信任它所加入的那台设备给出的成员操作集合（10.2）。

## 14. 与规格的偏离

| 规格 | 实际 | 原因 |
|---|---|---|
| §3.2 一台设备只属于一个圈，加入时放弃原来的单人圈 | 已在多设备圈里的设备调 `join` 返回 `already_in_circle`，需先 `leave_circle()`（新增方法） | 避免误扫票据就丢掉现有的圈 |
| §4.1 操作 | 每条操作带 `prev`（作者上一条操作的哈希）；签名域改为 `ferrybeam/op/2` | 作者日志成为哈希链，移除的截止点才能钉住被移除设备的全部过去（第 13 节） |
| §4.1 `MemberAdd { device }`、`MemberRemove { device }` | 两者都带 `circle_id` 和 `auth`；`MemberAdd` 带名字和平台；`MemberRemove` 带被撤销的标签和截止点 `(seq, hash)`；新增 `MemberAck` | 安全审查：按时间戳折叠的成员名单可以被已移除的设备倒填操作改写。现在的判定不使用时间戳（第 13 节） |
| §4.1 `File` | 带内容的 BLAKE3 哈希；`send_files` 因此要先把文件读一遍 | 安全审查：从非作者的成员处下载时，内容此前没有任何签名可核对 |
| §4.2 版本向量 | 版本向量是"已核实日志的长度"；接不上日志末尾的操作先等待、**不生效** | 哈希链要求按顺序核实。代价：信箱里先到的后一条要等前一条到了才显示（11.3） |
| §4.2 同步消息 | 增加了 `Have`（确认 / 请求重发）、`Reject`（带移除证明，可多条）；`Hello` 带自己签过的移除；新成员可先单向把准入送达（10.3） | 让发送方知道对方确实收到；让被移除的设备得知自己被移除；让互相移除的两半在全圈汇合 |
| §3 / §4 移除 | 移除和退出都不删除任何设备上的内容 | "被移除就清历史"可被伪造的移除利用；现在最坏结果只是成员关系变化 |
| §5 来源选择 | 作者返回"来源不可用"时，本轮若没有其他成员能提供，条目标记 `SourceUnavailable` 并停止自动重试 | 规格未说明；之后可手动 `download()` 再试 |
| §5 / §6 中转确认 | 询问只出现在接收方界面；发送方按自己看到的路径和双方策略决定发不发，需要同意时回 `NeedConfirm`，由接收方询问用户 | 接收方才有对应的时间线条目和界面；但文件字节走的是发送方选中的路径，所以由发送方把关（安全审查） |
| §5 传输格式 | 文件字节分帧，每帧带发送方所在路径；结尾带状态 | 接收方显示的"直连 / 中转"取自字节实际走的路径；发送方可以中途按策略停下 |
| §6 `DirectOnly` | 任一方是 `DirectOnly`，发送方就只在自己的路径是直连时发 | 更严格，符合"文件字节必须等路径变为 Direct 才发送" |
| §8 接口列表 | 新增：`start_shared`、`start_shared_blocking`、`block_on`、`is_initialized`、`item`、`leave_circle`、`pending_pairing_requests`、`network_changed`、`wait_synced`、`ingest_envelope`；事件新增 `CircleChanged`、`Lagged`、`SendPreparing`；`TransferProgress` 增加 `state` 和 `path` | 应用负责人真机验证后的要求，以及命令行端的需要 |
| §8 `set_push_token` / `handle_push` | 没有配置服务端时返回 `unsupported`（令牌仍会保存） | 与第一阶段行为保持一致，界面可据此提示"未配置服务端" |
| §4.3 一个信封一个操作 | 新增版本 2 信封，可装多个操作（见 10.5）；单个操作仍用版本 1 | 服务端文档建议合并小操作以减少请求和限速压力 |
| §4.3 投递 | 只投递本机自己写的操作（从信箱或直连收到的别人的操作不再转投） | 作者自己负责投递；避免把操作投回作者或重复投递 |
| §7 / §8 新增接口 | `server_status()`、`ServerStatus`；错误码 `mailbox_full`、`mailbox_forbidden`；`Tuning` 新增 6 个服务端相关字段 | 界面需要知道投递失败和待投递数量 |
| §2 Protobuf | 用 prost 派生宏手写消息，没有 `.proto` 文件 | 构建不依赖 `protoc`，Android 交叉编译更简单 |
| §6 地址发现 | 不使用 n0 的 DNS / pkarr 发布（只用 `presets::Minimal`） | 规格要求"不依赖第三方地址查询服务" |

## 15. 状态

更新时间：安全审查后的成员模型重做（第六次会话）。以下各小节按时间倒序，较早的小节里的测试数量是当时的数字。

**安全修复（第六次会话）——不兼容改动：线上格式和数据库布局都变了，旧数据目录需删除后重新配对**

- 已移除 / 已退出的设备仍能签出有效的成员操作、拉新身份进圈；倒填的反向移除能让别的设备删历史并使名单分叉：
  成员模型重做（第 13 节），操作成哈希链（10.1），移除带截止点，判定不用时间戳，移除不删内容。
- 中转策略只由接收方执行：改为发送方按自己的路径执行双方策略（10.4、11.4）。
- 文件条目没有内容哈希：`File` 操作带签名的 BLAKE3，任何来源的内容都按它校验（5.4、5.6）。
- 对外接口变化：新增事件 `send_preparing`（`Event::SendPreparing`，**穷尽匹配 `Event` 的调用方需要加一个分支**）；`send_files` 会先读一遍文件；
  `leave_circle` / 被移除后不再清理时间线；接不上作者日志的操作在补齐前不可见（11.3）；`TransferProgress.path` 取自发送方；
  数据库布局版本 2（旧库 `start` 报 `storage`）。`Node` 的方法签名没有变化。
- 测试：单元测试 99 个（成员模型 `membership::tests`，含每个场景的乱序比对；`store_tests` 含审查报告的三个场景、互相移除的各种到达顺序、
  分叉日志被钉到截止点、重新加入、别的圈的操作重放）；集成测试 48 个（`lifecycle` 10、`pairing_sync` 9、`policy_security` 8、`reconnect` 2、
  `server_mailbox` 10、`shared` 1、`transfer` 8），其中新增：互相移除在握手里交换并使两台都出圈、新成员先把准入送达尚未同步到的成员、
  两端看到的路径不同时由发送方执行双方策略、任何来源的内容都按签名哈希校验。全套连续 4 轮通过。
  `cargo clippy --all-targets` 无警告，`cargo fmt --check` 通过，`cargo ndk -t arm64-v8a check` 通过。
  命令行端未改代码即可编译，其完整冒烟 8 项通过。
- 未验证 / 已知不足：第 13.4 节的各项限制（其中第 3 项"不知情设备被骗另起单人圈"是按代码推断的，没有专门的测试）；
  应用桥接层（`app/rust`）因 `Event` 新增分支目前**编译不过**，需应用负责人补一个分支；真机、真实互联网中转、
  真实 NAT 下两端路径不一致的情形未验证（发送方把关只用测试钩子覆盖路径验证过）；`send_files` 对很大文件的哈希耗时没有在慢速存储上测过；
  握手、等待区、反向移除的各项上限是按估计定的，没有做过压力测试。

**冒烟与真机缺陷修复（第四次会话）**

**本次修复（详见各节）**

- 对端崩溃重启、或对端换网络后，最长约 30 秒连不回来（10.3、11.5）：`Hello` 带实例标识，旧会话加存活探测。
- 配对应答未送达就关闭导致配对半途失败（2.3、5.3）：`shutdown()` 等待在途应答；新增 `respond_pairing_wait`、错误码 `pairing_interrupted`。
- 有离线成员时 `shutdown()` 约 3 秒（2.3）；`shutdown()` 返回后数据目录仍被占用（2.3）。
- 路径在直连与中转间抖动时误弹"是否走中转"（6、11.4）：`relay_grace` 改为"连续处于中转的时长"，默认 15 秒；`peer_state` 降级延迟 3 秒。
  抖动本身在本机用两个命令行实例空闲 3 分钟没有复现，根因未确认。
- 新增：`FileItem.done_path`（4.1）、`uploads()` 与 `upload_progress` 事件（5.6、6）、`QUIET_LOG_DIRECTIVES`（11.2）。

新增测试：`tests/reconnect.rs`（2）、`tests/lifecycle.rs`（10）、单元测试 2 个。现在共 81 个单元测试、42 个集成测试。

**登记竞态修复（第五次会话）**：刚配对完对方还没登记新 `allow` 时，投递得到 `forbidden` / `not_found` 后不再清队列，改为长退避持续重试，
持续 10 分钟才报 `mailbox_forbidden`（第 9 节）；`shutdown()` 先发出未完成的登记（最多 2 秒）。新增 `Tuning::mailbox_refused_report_after`。
`tests/server_mailbox.rs` 新增 2 个：接收方登记晚于首次投递仍能从信箱拿到且发送方不报错；配对后立即关闭也能收到信箱内容。
现在共 81 个单元测试、44 个集成测试。

**已实现并通过自动化测试**

- 单元测试 79 个（新增 2 个：版本 2 信封的往返 / 篡改 / 版本混淆 / 尺寸上限，合并打包的上限与顺序）。
- 集成测试 30 个（同进程多个 `Node` + 进程内中转；`tests/server_mailbox.rs` 另起进程内 `ferrybeam-server`）：
  - 原有 22 个不变（`pairing_sync` 7、`transfer` 7、`policy_security` 7、`shared` 1）。
  - `tests/server_mailbox.rs`（8）：对方离线时投递、发送方关机后接收方启动从信箱拿到、三条文字合并成一个信封、信箱和直连各到一次不重复；
    `handle_push` 带内嵌信封（服务端已停也立即出现）/ 不带时去读信箱 / 坏信封（非信封字节、发给别人的、被篡改的）跳过并确认、不阻塞后面的；
    成员加入后新成员可投递、被移除成员（自己还不知道）持续被拒后得到 `mailbox_forbidden` 事件且继续重试；服务端不可达时启动不卡住
    （测得 3 秒左右）、局域网 / 中转同步照常、待投递留在队列，服务端恢复后自动登记并补投；`Offline` 策略不发任何请求、切回后先登记；
    `rate_limited` 按 `Retry-After` 等待后全部投递成功；`mailbox_full` 发事件、剩余留在队列，对方上线直连后队列清空且无重复；
    装不进信封的文字触发唤醒推送，且同一设备不重复唤醒。
- `cargo clippy --all-targets -p ferrybeam-core` 无警告；`cargo fmt --check` 通过。
- `cargo ndk -t arm64-v8a check -p ferrybeam-core` 通过（含 `ferrybeam-api` 的 reqwest / rustls 客户端）。

**未验证 / 已知不足**

- 官方中转的访问控制（未登记被拒、登记后重连）没有在测试里出现：测试用的 iroh 进程内中转不做访问控制。"登记成功后最多约 16 秒连上中转"
  是读 iroh 1.4.1 源码得出的，未实测。
- 真实 FCM 推送、Android 上 `handle_push` 的调用时限：未验证。
- 下载文件时唤醒作者：代码路径已接上，但只有"装不进信封的文字触发唤醒"有自动化测试。
- "路径由中转变直连"的自动开始，是用测试钩子覆盖路径来触发的；真实的连接内路径迁移（打洞成功后从中转升级）只在同机直连场景间接经过，
  没有在真实 NAT 环境下验证。
- 大于 100 MB 的文件、真实互联网中转、Windows 与 Android 之间的互传：未验证（命令行冒烟已改由他人负责）。
- Android 上只做了交叉 `check`，没有在真机上运行核心库的测试。
- Windows 上 `PlainKeyProtector` 的 `icacls` 收紧权限没有自动化断言。
- mDNS 测试依赖本机允许组播；在禁用组播的 CI 上会失败。

**不在本模块范围**：`ferrybeam-cli`、应用绑定、服务端本身（`ferrybeam-server` / `ferrybeam-api`）。
