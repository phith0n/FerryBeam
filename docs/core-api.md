# ferrybeam-core 接口说明

本文档描述核心库 `crates/ferrybeam-core` 对外的全部接口，目标是：只看这份文档就能写出命令行端和
Dart（flutter_rust_bridge）绑定。规格见 `docs/design.md`；与规格不一致的地方集中列在第 13 节。

目录：1 概览 · 2 生命周期与线程 · 3 配置 · 4 数据类型 · 5 方法 · 6 事件 · 7 错误码 · 8 密钥保护器 ·
9 离线投递接缝 · 10 线上协议 · 11 限制与行为细节 · 12 用法示例与绑定建议 · 13 与规格的偏离 · 14 状态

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
3. 读取设置，绑定 iroh 端点（优先复用上次的 UDP 端口），注册三个协议，启动 mDNS（可关）。
4. 给圈内每个其他成员启动一个拨号循环；恢复上次未完成的下载。
5. **不等待任何服务器**：没有网络、没有中转时照常返回，退化为仅局域网。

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
    pub server_url: Option<String>,        // 仅作为 server_url 设置的初始值（第二阶段才用到）
    pub default_relays: Vec<String>,       // 官方中转地址；空 = iroh 公共中转（开发阶段默认）
    pub key_protector: Arc<dyn KeyProtector>,          // 默认 PlainKeyProtector，见第 8 节
    pub offline_delivery: Option<Arc<dyn OfflineDelivery>>, // 默认 None（不投递），见第 9 节
    pub default_download_dir: Option<PathBuf>,         // 默认 <data_dir>/downloads
    pub initial_relay_policy: Option<RelayPolicy>,     // 尚未保存过策略时使用；默认 Default
    pub enable_mdns: bool,                 // 默认 true
    pub tuning: Tuning,                    // 超时与上限，默认值即规格值
}
impl NodeConfig { pub fn new(data_dir, device_name, platform) -> Self }   // 其余取默认
```

`Tuning` 的默认值：`relay_confirm_threshold` 20 MiB；`ticket_ttl` 10 分钟；`pairing_response_timeout` 120 秒；
`pairing_max_failures` 5；`dial_timeout` 20 秒；`reconnect_min` 0.5 秒、`reconnect_max` 30 秒（指数退避）；
`relay_grace` 3 秒（见 11.4）；`max_concurrent_downloads` 4；`event_capacity` 1024。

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
| `Failed` | 失败（`error_code` 说明原因），可 `download()` 重试 | `Queued` |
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
把设备移出圈（写 `MemberRemove` 操作）。立即生效：本机关闭与它的全部连接并拒绝之后的连接；其他成员同步到这条操作后同样处理；
被移除的设备得知后自动另起一个只有自己的新圈（见事件 `Error{removed_from_circle}`）。
被移除设备在移除者见到的最后一条操作之后写的内容，全圈统一丢弃。`id` 是自己时等同 `leave_circle`。
错误：`NotMember`。

`async fn leave_circle(&self) -> Result<()>`
主动退出：通知在线成员，然后本机另起单人新圈。本机自己写的时间线内容保留，别人写的从本机时间线移除（已下载的文件留在磁盘上）。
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
| `PairingUnreachable(原因)` | 用票据里的地址连不上对方（`Offline` 策略下票据的中转地址不会被使用） |
| `TicketRefused` | 对方不认这张票据（密钥错、已用过、已作废） |
| `PairingRejected` | 对方用户点了拒绝 |
| `PairingTimeout` | 对方在 `pairing_response_timeout` 内没有回应 |
| `Protocol` | 对方返回的快照不合法 |

`fn pending_pairing_requests(&self) -> Vec<PairingRequestInfo>`
当前等待回答的加入请求（按 `request_id` 升序）。界面启动晚于 `PairingRequest` 事件时用它补读。

`fn respond_pairing(&self, request_id: u64, accept: bool) -> Result<()>`
回答加入请求。`accept = true`：写入 `MemberAdd` 操作并把快照发给对方，随后发 `CircleChanged`。
错误：`NotFound`（请求不存在、已回答、已超时或对方已断开）。

### 5.4 发送

`fn send_text(&self, text: &str) -> Result<ItemId>`
错误：`InvalidArgument`（空）、`TooLarge`（超过 1 MiB）。超过约 16 KB 的文字不会进离线信箱，只走直连同步。

`async fn send_files(&self, paths: Vec<PathBuf>) -> Result<Vec<ItemId>>`
每个文件产生一条 `File` 条目；目录递归展开（跳过符号链接和空目录），目录内文件带
`rel_path = "<目录名>/<子路径>/<文件名>"`。一次调用涉及多个文件或任何目录时，所有条目共用一个 `batch_id`。
**不复制文件**：只记录绝对路径、大小、修改时间，别的设备下载时才读取；届时文件若已改动或删除，条目变为 `SourceUnavailable`。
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
对全圈删除一条（墓碑操作）。任何成员可删任何条目。正在进行的下载被取消并清掉 `.fbpart`；已保存的文件和发送方的源文件不动。
错误：`NotFound`。

### 5.6 文件下载

`fn download(&self, item: ItemId) -> Result<()>`
开始或重试下载。立即返回，进度通过事件报告。已有任务在跑时是空操作。小于等于"自动下载上限"的文件在条目到达时已自动调用过。
来源：先找条目作者，作者不在线时依次询问其他在线成员是否持有完整文件。
保存位置：`<下载目录>/<rel_path 的各级目录>/<清洗后的文件名>`，重名自动加序号（`a (1).txt`），绝不覆盖已有文件。
错误：`NotFound`（不是文件条目 / 已删除）、`InvalidState`（本机就是发送方；或已下载且文件仍在）。

`fn cancel(&self, item: ItemId) -> Result<()>`
取消进行中或等待中的下载，删除 `.fbpart`，状态回到 `Remote`。对未在下载的条目是空操作。错误：`NotFound`。

`fn confirm_relay(&self, item: ItemId, allow: bool) -> Result<()>`
回答 `RelayConfirmNeeded`。`true`：这个文件继续走中转；`false`：等直连（状态变 `WaitingDirect`，路径变直连后自动开始）。
回答按条目保存；取消下载会清除它。`DirectOnly` 策略下回答无效（始终等直连）。错误：`NotFound`。

### 5.7 设置

`fn settings(&self) -> Settings`
`async fn set_settings(&self, settings: Settings) -> Result<()>`（整体替换；先 `settings()` 再改字段再写回）

| 字段 | 默认 | 说明 |
|---|---|---|
| `relay_policy` | `Default` | 见 11.4。立即作用于等待中和进行中的下载。 |
| `auto_download_limit` | 桌面 / 命令行 `None`（不限），手机 20 MiB | `Some(0)` = 全部手动 |
| `download_dir` | `<data_dir>/downloads` | 必须是绝对路径，会被创建。只影响之后开始的下载。Android 传"下载/FerryBeam"的实际路径。 |
| `relay_url` | `None` | 自建中转地址；`None` 用默认中转 |
| `server_url` | 取自配置 | 第二阶段使用，目前只保存 |

改 `relay_url`，或在 `Offline` 与其他策略之间切换，会**重启网络端点**：所有连接断开后自动重连（会看到 `PeerState` 先 `offline`），
进行中的下载自动续传。错误：`InvalidArgument`（中转地址不是合法 URL、下载目录不是绝对路径）、`Io`（目录建不出来）、`Network`（重新绑定失败）。

### 5.8 事件与网络

`fn events(&self) -> EventStream`
每次调用得到一个独立的订阅，见第 6 节。

`async fn network_changed(&self)`
通知核心库"设备网络变了"。Android 上 iroh 无法自己感知网络切换，平台层应在连接变化回调里调用。
内部调用 iroh 的 `Endpoint::network_change()` 重新探测网络，并立即重试所有离线成员。随时可调，多调无害。

### 5.9 第二阶段预留

`async fn set_push_token(&self, token: Option<String>) -> Result<()>` → 目前恒返回 `Unsupported`
`async fn handle_push(&self, payload: &str) -> Result<()>` → 目前恒返回 `Unsupported`
`fn ingest_envelope(&self, envelope: &[u8]) -> Result<bool>`
解开一个发给本机的信箱信封并应用其中的操作，返回是否是新操作。**现在就可用且已测试**：重复、乱序、与直连同步交叉都安全。
错误：`Crypto`（不是发给本机的 / 被篡改 / 签名无效）、`TooLarge`（超过 16 KB）、`NotMember`（作者不是成员）。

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
| `peer_state` | `device, state` | 到某成员的同步连接建立、断开、路径在直连与中转之间切换。 | 更新该设备的连接标记 |
| `pairing_request` | `request_id, device, name, platform` | 有设备出示了有效票据，等待用户确认。 | 弹确认框 → `respond_pairing` |
| `transfer_progress` | `item, state, bytes_done, total, path` | 下载每次状态变化各一条；`Downloading` 期间约每 200 毫秒一条；完成时一条 `state = done`。`path` 是传输连接当前路径（`direct` / `relay`），没有连接时 `offline`；`done` 时是最后使用的路径。 | 更新进度条与"直连 / 中转"标记 |
| `relay_confirm_needed` | `item, size` | `Default` 策略下，大于等于阈值的文件要走中转。每次进入该等待状态发一次（传输中途路径从直连掉到中转也会发）。 | 询问用户 → `confirm_relay` |
| `error` | `code, message, item: Option<ItemId>` | 后台失败：下载失败（带 `item`）、源文件不可用（发送方和接收方各自触发）、本机被移出设备圈（`removed_from_circle`）。 | 按 `code` 显示本地化文案；`message` 是英文，仅供日志 |
| `lagged` | `missed` | 见上 | 重读全部状态 |

发送方没有上传进度事件（接收方拉取，发送方只是被动提供字节）。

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
| `already_in_circle` | `join` | 本机已在多设备圈里 |
| `not_member` | 多处 | 设备不是成员 |
| `not_found` | 多处 | 条目 / 请求不存在 |
| `invalid_state` | 多处 | 当前状态不适用该操作 |
| `data_dir_locked` | `start` | 数据目录被另一个运行中的实例占用 |
| `too_large` | 发送 | 文字、名字、文件数量超限 |
| `source_unavailable` | 事件 / 条目 | 源文件被改动或删除 |
| `hash_mismatch` | 事件 / 条目 | 收到的文件整文件校验失败（自动重试一次后仍失败） |
| `key_protector` | `start` | 密钥保护器包裹 / 解包失败，或密钥文件损坏 |
| `storage` | 任意 | 数据库错误 |
| `io` | 任意 | 文件系统错误（磁盘满、无权限、下载目录不可写） |
| `network` | 多处 | 绑定端口失败、连接失败 |
| `protocol` | 多处 | 对端发来不合法的数据 |
| `crypto` | 信封 | 解密或签名校验失败 |
| `unsupported` | 预留接口 | 第二阶段功能 |
| `shutdown` | 任意 | 节点已关闭 |
| `removed_from_circle` | 仅事件 | 本机被其他成员移出设备圈 |
| `no_source` | 预留 | 暂未使用 |

## 8. 密钥保护器

```rust
pub trait KeyProtector: Send + Sync + 'static {
    fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String>;    // 输入是 32 字节私钥
    fn unwrap(&self, wrapped: &[u8]) -> Result<Vec<u8>, String>; // 必须原样还原
}
```

- 核心库把 `wrap` 的输出加 4 字节魔数 `FBK1` 写入 `<data_dir>/identity.key`；启动时 `unwrap`。首次写入前会校验一次往返。
- 实现不得记录输入输出；必须可从任意线程调用；失败时返回的字符串会进入 `Error::KeyProtector`。
- `PlainKeyProtector`（默认，命令行端用）：不加密，依靠文件权限——Unix 上 `0600`；Windows 上用 `icacls` 去掉继承并只授予当前用户
  （尽力而为，失败只记警告）。
- 应用端应提供：Windows 用 DPAPI（`CryptProtectData`），Android 用 Keystore 包裹的 AES 密钥。这两个实现不在核心库里，
  放在桥接 crate（`app/rust`）或平台层。
- 换了保护器或 `identity.key` 损坏时 `start` 返回 `key_protector`，不会悄悄生成新身份。

## 9. 离线投递接缝（第二阶段接入点）

本阶段没有服务端客户端。核心库已经做完的部分：

- 信封编解码 `ferrybeam_core::envelope::{seal, open, fits_in_envelope, MAX_ENVELOPE_BYTES}`（规格 4.3，格式见 10.5）。
- 投递时机：本机**新产生**的操作，对每个当前未连上的成员，若封好后不超过 16 KB，就调用 `OfflineDelivery::deliver`
  （后台任务，30 秒超时，失败只记调试日志，不重试——之后的直连同步会补齐）。
- 接收：`Node::ingest_envelope`。

```rust
pub trait OfflineDelivery: Send + Sync + Debug + 'static {
    fn deliver(&self, recipient: DeviceId, envelope: Vec<u8>) -> DeliveryFuture<'_, ()>;
    fn wake(&self, recipient: DeviceId) -> DeliveryFuture<'_, ()>;
    fn fetch(&self, limit: u32) -> DeliveryFuture<'_, (Vec<MailboxMessage>, bool)>;
    fn ack(&self, up_to_id: u64) -> DeliveryFuture<'_, ()>;
    fn register(&self, allow: Vec<DeviceId>, push_token: Option<String>) -> DeliveryFuture<'_, ()>;
}
```

目前只有 `deliver` 被核心库调用；`NoDelivery` 是空实现。第二阶段要补的（都不需要改现有结构）：

1. 基于 `ferrybeam-api` 的 `OfflineDelivery` 实现。它需要设备私钥来签请求（`ferrybeam-api` 的签名者用 32 字节种子，
   与 iroh `SecretKey::to_bytes()` 相同），所以应在核心库内部用节点持有的密钥构造，而不是由应用通过 `NodeConfig` 传入。
2. `Node::start` 里先 `register` 再连官方中转（服务端的中转访问控制要求设备先登记，否则中转拒绝连接）；成员变化时重新 `register` 更新 `allow`。
3. `set_push_token`、`handle_push`（解内嵌信封 → `fetch` / `ack` 循环 → 调 `network_changed` 式的立即重连）、对离线成员调 `wake`。

## 10. 线上协议摘要（写协议测试工具时用）

三个 ALPN，常量在 crate 根：`ALPN_PAIR = "ferrybeam/pair/1"`、`ALPN_SYNC = "ferrybeam/sync/1"`、`ALPN_XFER = "ferrybeam/xfer/1"`。
帧格式：4 字节大端长度 + 一条 Protobuf 消息（`ferrybeam_core::proto` 里的类型，字段号是线上契约，只增不改）。
帧长上限：配对 256 KiB、同步 8 MiB、传输控制帧 4 KiB。

### 10.1 操作

`SignedOp { payload, signature }`，`payload` 是编码后的 `OpPayload { author(32), seq, timestamp, body }`，
签名是作者对 `"ferrybeam/op/1\0" || payload` 的 Ed25519 签名。保存和转发时原样保留 `payload` 字节。
`body` 六种：`Text`、`File`、`Delete`、`MemberAdd{circle_id, device, name, platform}`、
`MemberRemove{circle_id, device, last_seq}`、`DeviceInfo{name, platform, relay_url}`。
不认识或超限的 `body` 照常保存和转发，但没有本地效果。

### 10.2 配对

加入方开一条双向流，发 `PairRequest{secret, name, platform}`；发起方回 `PairResponse{status, circle_id, members[], add_op}`，
`status`：`Accepted=1 / Rejected=2 / Refused=3 / Expired=4 / Timeout=5`。

### 10.3 同步

拨号方开一条双向流。双方各发 `SyncFrame::Hello{circle_id, vv[], proof?}`（`vv` 是每个作者"无缺口的最大 seq"，
`proof` 是把自己加进圈的那条 `MemberAdd`）。接受方不认对方时回 `Reject{code, proof?}` 后关闭（`NotMember=1`、`CircleMismatch=2`；
`proof` 是解释原因的 `MemberRemove`）。之后双方各自：先发对方缺的成员类操作，再发其余操作（`Ops{ops[], backlog_done, vv[]}`，
补发结束的那一帧 `backlog_done = true`），然后实时转发新操作。收到 `Ops` 后回 `Have{vv[]}`；`Have{resync: true}` 请求对方按该向量重发。
同一对设备间出现两条连接时，双方都保留"ID 较小的一方拨出"的那条。

### 10.4 文件传输

接收方每个文件开一条双向流：`XferRequest{author, seq, offset}` → `XferHeader{status, size}` → 原始字节 `size - offset` 个 →
`XferTrailer{blake3(32)}`。`status`：`Ok=1 / NotFound=2 / SourceUnavailable=3 / BadOffset=4 / Busy=5`。
同一连接上可并发多条流（服务方每连接最多 16 条，超出回 `Busy`）。

### 10.5 信封

`0x01 || 一次性 X25519 公钥(32) || ChaCha20-Poly1305 密文`；明文是 `SignedOp`。
接收方 X25519 公钥由其 Ed25519 公钥换算；密钥 = `BLAKE3-derive-key("ferrybeam envelope v1 key", 共享密钥 || 一次性公钥 || 接收方 Ed25519 公钥)`；
nonce 全零（每个信封的密钥都是新的）；附加数据 = `"ferrybeam envelope v1" || 接收方 Ed25519 公钥`。总长不超过 16 384 字节。

## 11. 限制与行为细节

### 11.1 上限

文字 1 MiB；文件名 1024 字节（落盘时截到 200 字节并保留扩展名）；相对路径 4096 字节、目录深度 32；设备名 128 字节；
一次发送 10 000 个文件；时间线一页 500 条；并发下载 4 个；未回答的加入请求 8 个。

### 11.2 来自对端的输入

- 文件名：去掉路径部分，替换控制字符和 `< > : " / \ | ? *` 以及 Unicode 方向控制符 / 斜杠形近字符，去掉首尾空格和结尾的点，
  `.` `..` 和空名变成 `file`，Windows 保留名（`CON`、`NUL`、`COM1`… 含带扩展名的）加前缀 `_`。
- `rel_path`：丢弃空段、`.` 和 `..`，每一段按文件名规则清洗；写入前再做一次"必须在下载目录内"的检查。
- 所有帧先检查长度再分配；操作先验签名、再看作者是否成员（或是否在被移除时的截止序号之内）。
- 日志（`tracing`）里只出现设备 ID 前 10 位、条目 ID、状态和错误原因；不含私钥、票据密钥、消息正文、文件内容。
  文件名和路径只会出现在返回给调用者的错误里。核心库不安装日志订阅者，由宿主程序决定输出到哪里。

### 11.3 成员与时间线的一致性

- 操作可以重复、乱序、带缺口到达（直连或信箱），结果相同；有缺口的操作立即可见，同步时仍会补齐缺口。
- 同一毫秒内不同设备写的条目没有"天然顺序"，但所有设备看到的顺序一致（按 `(hlc, author, seq)`）。
- 成员名单是对全部成员操作按时间戳折叠的结果；只有当时在册的成员发出的增删才算数；`MemberAdd` / `MemberRemove` 绑定 `circle_id`，
  别的圈的成员操作不会影响本圈。
- 删除数据库但保留 `identity.key` 会导致本机序号从 1 重新开始、与其他设备手里的旧操作冲突——要重置请删除整个数据目录。

### 11.4 中转策略的精确行为

策略在接收方和发送方**各自**按本机设置执行，对每一块数据（256 KiB）检查一次，所以传输中途路径变化立即生效且不中断流。

| 本机策略 | 作为接收方（路径是中转时） | 作为发送方（路径是中转时） |
|---|---|---|
| `Default` | 文件小于阈值（20 MiB）直接收；大于等于阈值暂停并发 `RelayConfirmNeeded` | 不限制 |
| `DirectOnly` | 不收文件字节，状态 `WaitingDirect` | 回应请求头，但不发文件字节，直到路径变直连 |
| `Offline` | 不配置中转，不存在中转路径 | 同左 |

- 路径是直连时永远放行。文字和成员等小操作的同步在 `Default` / `DirectOnly` 下都可以走中转。
- 新建的传输连接通常先落在中转上、片刻后升级为直连，所以在连接建立后的 `relay_grace`（3 秒）内，不会因为"暂时是中转"去打扰用户。
- 判断依据是 iroh `Connection::paths()` 里被选中的路径；没有选中路径时按中转处理（保守）。

### 11.5 连接

- 对每个成员维持一条长期的同步连接（断开后 0.5 秒起指数退避到 30 秒重拨；mDNS 发现对方或 `network_changed()` 时立即重拨）。
- 文件传输用按需建立的另一条连接，空闲 30 秒后关闭。
- 拨号地址来源：对方 `DeviceInfo` 里的中转地址（非 `Offline` 时）、记住的最近 8 个直连地址、票据里的地址、mDNS（服务名 `ferrybeam`）。
- 本机使用的中转地址变化时自动写一条 `DeviceInfo` 操作。

### 11.6 续传

`.fbpart` 与最终文件同目录同名加后缀。续传偏移取 `.fbpart` 的实际长度（不依赖数据库里的进度），已有部分会重新参与整文件哈希。
校验失败：清空重下一次，再失败则 `Failed{hash_mismatch}`。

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
- 密钥保护器由桥接层实现后放进 `NodeConfig::key_protector`。

## 13. 与规格的偏离

| 规格 | 实际 | 原因 |
|---|---|---|
| §3.2 一台设备只属于一个圈，加入时放弃原来的单人圈 | 已在多设备圈里的设备调 `join` 返回 `already_in_circle`，需先 `leave_circle()`（新增方法） | 避免误扫票据就丢掉现有的圈 |
| §4.1 `MemberAdd { device }`、`MemberRemove { device }` | 增加了字段：两者都带 `circle_id`；`MemberAdd` 带名字和平台；`MemberRemove` 带 `last_seq` | 设备换圈后旧日志里的成员操作不能污染新圈；被移除设备的操作需要一个全圈一致的截止点，否则各设备时间线不一致 |
| §4.2 版本向量 | 操作允许带缺口保存并立即生效，版本向量仍是"连续收到的最大 seq" | 让信箱来的操作在缺口未补齐时也能显示（规格要求乱序 / 重复结果相同） |
| §4.2 同步消息 | 增加了 `Have`（确认 / 请求重发）和 `Reject`（带移除证明） | 让发送方知道对方确实收到；让被移除的设备能得知自己被移除 |
| §5 来源选择 | 作者返回"来源不可用"时，本轮若没有其他成员能提供，条目标记 `SourceUnavailable` 并停止自动重试 | 规格未说明；之后可手动 `download()` 再试 |
| §5 / §6 中转确认 | "需要确认"只由接收方发起；发送方在 `Default` 下不询问 | 规格只说"发出事件"，接收方才有对应的时间线条目和界面 |
| §6 `DirectOnly` | 收发两侧都强制 | 更严格，符合"文件字节必须等路径变为 Direct 才发送" |
| §8 接口列表 | 新增：`start_shared`、`start_shared_blocking`、`block_on`、`is_initialized`、`item`、`leave_circle`、`pending_pairing_requests`、`network_changed`、`wait_synced`、`ingest_envelope`；事件新增 `CircleChanged`、`Lagged`；`TransferProgress` 增加 `state` 和 `path` | 应用负责人真机验证后的要求，以及命令行端的需要 |
| §8 `set_push_token` / `handle_push` | 返回 `unsupported` | 本阶段范围外 |
| §2 Protobuf | 用 prost 派生宏手写消息，没有 `.proto` 文件 | 构建不依赖 `protoc`，Android 交叉编译更简单 |
| §6 地址发现 | 不使用 n0 的 DNS / pkarr 发布（只用 `presets::Minimal`） | 规格要求"不依赖第三方地址查询服务" |

## 14. 状态

更新时间：核心库收尾（第二次会话）。

**已实现并通过自动化测试**

- 单元测试 77 个：日志合并与乱序 / 重复 / 缺口、签名校验、成员增删与截止序号、换圈、文件名清洗、票据、信封、
  混合逻辑时钟、密钥文件与保护器、目录锁、配对密钥校验、策略判定表、不覆盖已有文件的改名。
- 集成测试 22 个（同进程多个 `Node` + 进程内中转）：
  - `tests/pairing_sync.rs`（7）：配对与确认事件、拒绝 / 重用 / 伪造 / 超时 / 过期票据、双向文字、重启后补发、三设备收敛与多订阅者、
    成员移除与主动退出后重新配对、`Offline` 策略无任何服务器配对并传文件、mDNS 在双方都换端口后重新发现对方。
  - `tests/transfer.rs`（7）：哈希一致、重名加序号、空文件、目录结构与并发、手动下载 / 取消 / 删除、接收方重启续传、
    发送方重启续传（两者都精确核对了"重发字节数 = 总长 − 已收"）、作者离线时从其他成员获取、源文件改动 / 删除。
  - `tests/policy_security.rs`（7）：真实中转路径上的 `Default`（小文件直传、大文件询问、继续 / 等直连）、`DirectOnly`（接收方和发送方）、
    传输中途路径变化暂停与继续、陌生设备和被移除设备的密钥在同步与传输协议上被拒绝、信箱信封与直连同步幂等、设置持久化与切换 `Offline` 重绑端点。
  - `tests/shared.rs`（1）：共享实例幂等、无运行时线程调用、关闭后重开。
- `cargo clippy --all-targets -p ferrybeam-core` 无警告；`cargo fmt --check` 通过。
- `cargo ndk -t arm64-v8a check -p ferrybeam-core` 通过（见交付报告）。

**未验证 / 已知不足**

- "路径由中转变直连"的自动开始，是用测试钩子覆盖路径来触发的；真实的连接内路径迁移（打洞成功后从中转升级）只在同机直连场景间接经过，
  没有在真实 NAT 环境下验证。
- 大于 100 MB 的文件、真实互联网中转、Windows 与 Android 之间的互传：未验证（命令行冒烟已改由他人负责）。
- Android 上只做了交叉 `check`，没有在真机上运行核心库的测试。
- Windows 上 `PlainKeyProtector` 的 `icacls` 收紧权限没有自动化断言。
- mDNS 测试依赖本机允许组播；在禁用组播的 CI 上会失败。

**不在本模块范围**：`ferrybeam-cli`（已改由他人负责）、服务端信箱 / 推送（第二阶段）。
