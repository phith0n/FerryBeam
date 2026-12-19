# ferrybeam-core 接口说明

本文档描述核心库 `crates/ferrybeam-core` 对外的全部接口，目标是：只看这份文档就能写出命令行端和
Dart（flutter_rust_bridge）绑定。规格见 `docs/design.md`；与规格不一致的地方集中列在第 14 节；
成员模型（规则集 Ω：谁算成员、移除为什么是终局的、代价是什么）在第 13 节。
**消息模型是点对点的**（`docs/p2p-design.md`，2026-11-18 起）：每条消息写明发给哪几台设备，只在作者与这些设备之间传递；
设备圈的日志（成员账本）只记成员变更和设备信息。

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
  `identity.key`（经密钥保护器包裹的设备私钥）、`ferrybeam.db`（SQLite）、`lock`、`files/`（FerryBeam 保管的文件：收到的文件、
  下载中的 `.fbpart`、手机交给核心库保管的待发送文件，见第 16 节）。数据目录可以在两次启动之间整体搬家（iOS 更新会这样），
  `files/` 下的文件在数据库里按相对数据目录的位置记录。
- 数据库布局版本是 4（去掉 `learned`，2026-11-18）。发布前不做任何迁移：布局不一致的数据库 `Node::start` 返回 `storage` 错误（文案提示删除数据目录）。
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
  `node.block_on(node.pair(ticket))`（`fn block_on<F: Future>(&self, f: F) -> F::Output`，同样不能在异步代码里调用）。
- 事件流不重放历史（见第 6 节），所以**一切状态都可重读**：`device()`、`circle()`、`timeline()`、`item()`、`conversations()`、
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
    pub device_name: String,               // 仅首次启动时使用；空串则用设备 ID 前 8 位
    pub platform: Platform,                // 本机平台
    pub official_services: bool,           // 默认 true：中转设置为 Official、服务端地址未设置时用官方中转 / 官方服务端。
                                           // 测试与开发设 false：这两种情况下改用 iroh 公共中转、不用服务端
    pub key_protector: Arc<dyn KeyProtector>,          // 默认 PlainKeyProtector，见第 8 节
    pub offline_delivery: Option<Arc<dyn OfflineDelivery>>, // 默认 None = 内置服务端客户端；Some = 只调它的 deliver，见第 9 节
    pub initial_relay_policy: Option<RelayPolicy>,     // 尚未保存过策略时使用；默认 Default
    pub enable_mdns: bool,                 // 默认 true
    pub enable_ble: bool,                  // 默认 false；应用打开，命令行端不开。见 5.8a
    pub tuning: Tuning,                    // 超时与上限，默认值即规格值
}
impl NodeConfig { pub fn new(data_dir, device_name, platform) -> Self }   // 其余取默认

pub const OFFICIAL_RELAY: &str = "https://relay.ferrybeam.com";    // 官方中转
pub const OFFICIAL_SERVER: &str = "https://api.ferrybeam.com";     // 官方服务端
```

官方地址是核心库里的常量，所有构建都一样。"没有选过"本身就表示官方，不在首次启动或任何时候写入默认值；
只有用户明确改过的设置才会存下来。测试和开发路径（核心库集成测试、命令行端测试与冒烟、应用的测试钩子构建）
一律把 `official_services` 设为 false，不碰官方服务（服务端每台最多登记 500 台设备）。
测试专用的 `TestOptions::server_url`（特性 `test-utils`）在服务端地址未设置时代替官方服务端。

`Tuning` 的默认值：`default_slow_file_limit` 10 MiB（设置 `slow_files` 没存过时的"超过多大先问"，见 11.4）；`shared_relay_file_cap` 100 MiB（共享中转的硬上限，嵌入程序可改；默认就有上限，忘了设置的程序也受限，见 11.4）；`ticket_ttl` 10 分钟（文字票据）；`qr_ticket_ttl` 60 秒（二维码票据，见 5.3）；`pairing_response_timeout` 120 秒；
`pairing_max_failures` 5；`dial_timeout` 20 秒；`ticket_relay_wait` 5 秒（出票据时等中转的上限，见 5.3）；`pairing_relay_head_start` 5 秒（加入时先只走中转的时长，见 11.5）；`pairing_relay_wait` 30 秒（加入时本机还没连上自己的中转——刚恢复网络，iroh 重拨中转可能要几十秒——就把这次拨号的超时延长到网络开始工作后这么久，直连照常在先行时间后尝试）；`reconnect_min` 0.5 秒、`reconnect_max` 30 秒（指数退避；成员离线超过 10 分钟后上限放宽到 4 倍、超过 1 小时放宽到 10 倍，见 11.5）；
`join_sync_timeout` 30 秒（加入方等待显示自己准入的日志的时限，重启后同样适用，见 5.3）；`relay_grace` 15 秒（见 11.4）；`max_concurrent_downloads` 4；`event_capacity` 1024。
磁盘保护（见 11.7）：`max_file_size` 64 GiB（单个文件的硬上限，超过的一律不下载，手动也不行）；`min_free_space` 1 GiB
（下载完成后数据目录所在卷必须仍留出的空间，实际取它与卷容量 1/10 中较小者）；`stale_part_after` 7 天（启动时清理多久没变化的 `.fbpart`）。
存储空间（第 16 节）：`storage_warn_used` 5 GiB、`storage_warn_free_percent` 10（两条提醒条件）；`orphan_grace` 1 小时（没有条目引用的文件多久没改动才删）。
服务端相关（第 9 节）：`server_register_timeout` 3 秒（启动时等登记的上限）；`server_request_timeout` 15 秒（其余每个请求）；
`mailbox_poll_interval` 60 秒（运行期间定期读信箱的间隔，桌面端没有推送靠它）；`server_retry_min` 2 秒、`server_retry_max` 300 秒
（登记、投递、读信箱失败后的指数退避）；`wake_interval` 120 秒（同一设备两次唤醒的最短间隔）；
`mailbox_refused_report_after` 10 分钟（某成员持续拒收多久才发 `mailbox_forbidden` 事件）。
消息（`docs/p2p-design.md` 6.4）：`delivery_ttl` 30 天（一直没能交出去——还是 `waiting`——的投递多久后标为 `expired`、不再重试；
本机发出的文件在清理规则下最多受保护这么久）。
蓝牙（5.8a）：只为找不在的成员开蓝牙时一直广播、分段扫描——`ble_scan_continuous` 5 分钟（找人开始后一直扫的时长）、
`ble_scan_window` 10 秒（之后每个扫描窗口的长度）、`ble_scan_period` 60 秒（到 `ble_scan_slow_after` 为止的窗口周期）、
`ble_scan_slow_after` 30 分钟、`ble_scan_slow_period` 180 秒（此后的窗口周期）；周期另有每段找人随机取一次的 0–10% 抖动。

中转的选择：策略为 `Offline` → 不配置任何中转；否则按 `relay` 设置：`Custom(url)` → 这一个地址；`IrohPublic` → iroh 公共中转
（iroh 自己在它的几个中转里选最近的）；`Official`（没有选过）→ `OFFICIAL_RELAY`（`official_services` 为 false 时 iroh 公共中转）。
选了哪个就用哪个：不探测可用性，连不上也不换用别的。是否连上用 `Node::relay_connected()` 查（5.1）。
核心库只用 iroh 的 `presets::Minimal`，**不启用** n0 的 DNS / pkarr 地址发布，设备地址只通过票据、`DeviceInfo` 操作、
mDNS 和"上次直连地址"传播。

**中转的配置约定**：同一个圈里的设备应当使用**同一组**中转（都用官方中转，或都用 iroh 公共中转，或同一个自建中转）。拨号时核心库经过
"对方最近宣告的中转 + 本机配置的全部中转"（11.5），所以只要对方的 home relay 在这组里，双方各自换了中转也能找到彼此。
生产环境建议只配**一个**官方中转地址：此时不存在"双方选了不同中转"的问题，也没有额外的中转连接。
- **代价（配置多个中转时）**：每次拨号都会经过每个配置的中转（开发期的 iroh 公共中转是 4 个），对每个中转各建一条连接。
  某个成员离线期间，同步每隔最多 `reconnect_max`（30 秒；离线超过 10 分钟后 2 分钟、超过 1 小时后 5 分钟）重拨一次，所以这些连接会一直在（大多闲置）；拨号停止后，没有流量的
  中转连接由 iroh 在 60 秒后关闭（iroh 1.4.1 `RELAY_INACTIVE_CLEANUP_TIME`）。在手机上这意味着成员长期离线时多几条常驻连接，
  有额外的耗电和流量；每个配置的中转也都会持续看到"本机 IP + 本机在找哪台设备"。只配一个中转时没有这些额外代价。
- **隐私**：只接触**本机配置的**中转（加上对方自己宣告的那一个），也就是自家运营或用户自己填的中转，不新增任何第三方。中转本来就能看到
  连接到它的设备 ID 和每个包要送给哪个设备 ID；多经过几个中转只是让同一组中转都看到"这台设备在找那台设备"。不启用 n0 的 DNS / pkarr 地址发布。
- 用户在高级设置里填了**不同的**自建中转时，只能靠对方宣告的地址；对方断开期间换了自建中转，要等它主动连过来（或经服务端信箱收到它的
  `DeviceInfo`）。

## 4. 数据类型

文本表示与 JSON：

| 类型 | 说明 | 文本 / JSON |
|---|---|---|
| `DeviceId` | 32 字节 Ed25519 公钥 = iroh `EndpointId` | 64 位小写十六进制；`FromStr`、`Display`、`short()`（前 8 位） |
| `CircleId` | 16 字节随机数 | 32 位十六进制 |
| `ItemId { author: DeviceId, seq: u64 }` | 一条消息（时间线条目）的标识：`seq` 是这条消息的 `stamp`（作者的混合逻辑时钟，约 18 位十进制），不是日志位置。同一条消息在所有当事设备上 ID 相同 | `<author 十六进制>:<stamp>`；`FromStr`、`Display` |
| `SendTo` | 发给谁：`All`（发送那一刻的全部其他在册成员）或 `Devices(Vec<DeviceId>)` | `{"kind":"all"}` / `{"kind":"devices","devices":["…"]}` |
| `Scope` | 时间线范围：`Everything`（全部）、`All`（"所有设备"对话）、`With(DeviceId)`（与某台设备的对话） | `{"kind":"everything"}` / `{"kind":"all"}` / `{"kind":"with","device":"…"}` |
| `DeliveryState` | 见 4.1 | snake_case |
| `Platform` | `Windows \| Android \| Linux \| Macos \| Ios \| Cli` | 小写：`windows` … `cli` |
| `ConnState` | `Offline \| Relay \| Bluetooth \| Direct` | `offline` / `relay` / `bluetooth` / `direct`。`is_slow()`：`Relay` 和 `Bluetooth` 是"慢速线路"，文件的策略对两者一样（11.4）。2026-11-19 新增 `Bluetooth`（公开类型变更，此前蓝牙算 `Direct`） |
| `RelayPolicy` | `Default \| Offline` | `default` / `offline`。只表示用不用服务器。2026-11-19 去掉了 `DirectOnly`（公开类型变更），文件规则移到 `SlowFiles` |
| `SlowFiles` | `AskAbove(u64) \| Unlimited \| Never` | 文件经慢速线路（中转、蓝牙）的规则，见 11.4。存储和 JSON 形式：字节数（JSON 里是数字）/ `unlimited` / `never` |
| `FileState` | 见 4.2 | snake_case |
| `ErrorCode` | 见第 7 节 | snake_case；`as_str()`、`parse()` |

```rust
pub struct DeviceInfo { id, name, platform, relay_url: Option<String>, direct_addrs: Vec<String> }
pub struct Member { id, name, platform, relay_url: Option<String>, is_self: bool,
                    state: ConnState,   // 自己恒为 Offline
                    in_sync: bool,      // 见 5.2
                    rtt_ms: Option<u32> } // 当前路径的往返时间；离线和自己为 None
pub struct Circle { id: CircleId, members: Vec<Member>, leaving: bool }   // 只含在册成员；自己排第一，其余按名字；leaving 见 13.5
pub struct Settings { relay_policy, auto_download_limit: Option<u64>,
                      relay: RelayChoice, server_url: Option<String> }
pub enum RelayChoice { Official, IrohPublic, Custom(String) }  // JSON：{"mode":"official"} / {"mode":"iroh_public"} / {"mode":"custom","url":"…"}
pub struct PairingRequestInfo { request_id: u64, device: DeviceId, name: String, platform: Platform }
pub struct ServerStatus { url: Option<String>,  // 在用的服务端：server_url 设置，未设置时官方服务端；未配置时 None
                          configured: bool,   // 有服务端可用（见上）且使用内置客户端
                          active: bool,       // configured 且策略不是 Offline
                          registered: bool,   // 服务端持有本机登记（就本机所知）
                          pending_deliveries: u64 }  // 待进信箱的：排队的账本操作 + 还是 waiting 的消息，每项 × 每个接收方算一条
```

### 4.1 时间线条目（消息）

时间线上的每一条是一条**消息**（文字或文件），由作者签名、写明接收名单（`docs/p2p-design.md` 第 4 节）。
本机只持有自己发出的和发给本机的消息。撤回（`Retract`）和本版本不认识的消息也是消息，但不出现在时间线上。

```rust
pub struct TimelineItem {
    pub id: ItemId,                 // (author, stamp)
    pub timestamp_ms: u64,          // stamp 的毫秒部分（Unix 毫秒），用于显示
    pub hlc: u64,                   // 完整 stamp；排序键是 (hlc, id.author)
    pub author_name: String,        // 作者在册时取当前名字，否则取本机见过的最后一个名字（换圈、被移除后仍可显示）
    pub is_mine: bool,
    pub to_all: bool,               // 作者选的是"所有设备"（"所有设备"对话）
    pub recipients: Vec<Recipient>, // 接收名单（本机是接收者时含本机），按设备 ID 排序，带名字
    pub deliveries: Vec<Delivery>,  // 仅本机发出的：每个接收者的投递状态，与 recipients 同序；收到的消息为空
    pub content: ItemContent,       // JSON 中被展平
}
pub struct Recipient { pub device: DeviceId, pub name: String, pub platform: Option<Platform>, pub is_self: bool }
// name / platform：在册成员取当前值，否则取本机见过的最后一个（从没见过时 name 是 ID 前 8 位、platform 是 None）
pub struct Delivery  { pub device: DeviceId, pub state: DeliveryState, pub updated_ms: u64 }
pub enum DeliveryState { Waiting, Sent, Delivered, Expired, Cancelled, Refused }   // JSON：snake_case
pub enum ItemContent { Text { text: String }, File(FileItem) }
pub struct FileItem {
    pub name: String,              // 发送方给的原始文件名，仅用于显示（落盘用清洗后的名字）
    pub size: u64,
    pub mime: String,
    pub batch_id: Option<String>,  // 同一次发送的多个文件共用（十六进制）；单个文件为 None
    pub rel_path: Option<String>,  // 文件夹内相对路径 "目录名/子目录/文件名"，用 / 分隔；非文件夹为 None
    pub state: FileState,
    pub bytes_done: u64,           // Local / Done 时等于 size；下载中每秒落库一次（实时进度看事件）
    pub local_path: Option<PathBuf>, // Local：源文件；Done：本机这份文件。FerryBeam 保管的文件按当前 data_dir 解析成绝对路径，预览就用它
    pub internal: bool,            // local_path 在 FerryBeam 内部（data_dir/files/ 下）：可导出、可清理；false = 桌面端按原位置引用的文件
    pub stored_at_ms: Option<u64>, // 内部副本出现的时间（下载完成 / 移进内部）
    pub exported_at_ms: Option<u64>, // 最近一次 export / mark_exported 的时间
    pub error: Option<String>,     // 英文说明，仅供日志
    pub error_code: Option<ErrorCode>, // Failed / SourceUnavailable 的机器可读原因，界面据此本地化
    pub path: ConnState,           // 正在进行的下载当前走的路径；没有传输连接时为 Offline
    pub done_path: Option<ConnState>, // 仅本机下载完成的条目：完成时所走的路径（direct / relay / bluetooth），已持久化；其余为 None
}
```

`FileItem.recipients` 已删除（接收名单在 `TimelineItem.recipients`）。

**投递状态**（作者对每条自己发出的消息、每台接收设备各一个；**文字和文件完全相同**——文件只是大一点，对方拿到完整文件才算送达。
只前进不后退：`waiting → sent → delivered`；`waiting` 可以变为 `expired`；`waiting` / `sent` 可以变为 `cancelled` / `refused`）：

| 状态 | 含义 | 界面用词 |
|---|---|---|
| `waiting` | 还没交给任何人 | 等待对方上线 |
| `sent` | 在路上：在对方的服务端信箱里，或（文件）对方已知道这条消息、但还没拿到完整文件 | 已发出 |
| `delivered` | 对方已经有了：文字是对方设备确认收到，文件是对方已完整下载并校验通过（从本机，或从别的接收设备拿到后向本机回报） | 已送达 |
| `expired` | `Tuning::delivery_ttl`（30 天）一直是 `waiting`，不再重试 | 未送达 |
| `cancelled` | 对方确定不再是成员（已知被移除或退出、准入被作废）、本机换圈 / 开始离开，或消息在送到前被本机删除 / 撤回。对方只是暂时"待定"（11.3）时**不**取消 | 不显示，或"已取消" |
| `refused` | 对方明确拒收（不应出现：有缺陷或对方不守规矩） | 发送失败 |

**内部步骤**（`deliveries.state`，不对外）：`waiting`(1) → `mailed`(2，进了信箱) → `received`(3，对方回执 `received`；文件只是条目到了) → `done`(4，仅文件，
对方回报 `file_done` 或本机把整个文件发完)；另有 `expired`(5)、`cancelled`(6)、`refused`(7)。对外：`mailed` → `sent`；`received` 文字 → `delivered`、
文件 → `sent`；`done` → `delivered`。下文协议部分说的 `mailed` / `delivered`（回执）/ `fetched` 指这些内部步骤：`delivered` 即 `received`，`fetched` 即 `done`。
（2026-11-19 起；之前对外有 `mailed` 和仅文件的 `fetched`，"已送达"在文件上只表示条目到了，机主认为两种消息含义不一致而改。）

```rust
pub struct Conversation {           // conversations() 的一项
    pub scope: Scope,               // All 或 With(设备)，直接传给 timeline()
    pub name: String,               // 设备名；All 时为空，由界面给文案
    pub platform: Option<Platform>, // 设备平台（在册成员取当前值，否则取见过的最后一个）；All 时为 None
    pub is_member: bool,            // 该设备现在是否在册（All 恒为 true）
    pub last: Option<TimelineItem>, // 最近一条
}
```

JSON 例：

```json
{"id":"ab12…ef:117632523434721280","timestamp_ms":1794730797073,"hlc":117632523434721280,"author_name":"电脑","is_mine":false,
 "to_all":false,"recipients":[{"device":"cd34…","name":"手机","platform":"android","is_self":true}],"deliveries":[],
 "kind":"file","name":"a.bin","size":1234,"mime":"application/octet-stream","batch_id":null,"rel_path":null,
 "state":"downloading","bytes_done":512,"local_path":null,"internal":false,"stored_at_ms":null,"exported_at_ms":null,
 "error":null,"error_code":null,"path":"direct","done_path":null}
{"id":"cd34…:117632523434721281", …, "is_mine":true,"to_all":true,
 "recipients":[{"device":"ab12…","name":"电脑","platform":"windows","is_self":false},{"device":"ef56…","name":"平板","platform":"ios","is_self":false}],
 "deliveries":[{"device":"ab12…","state":"delivered","updated_ms":1794730797100},{"device":"ef56…","state":"waiting","updated_ms":1794730797073}],
 "kind":"text","text":"你好"}
{"scope":{"kind":"with","device":"ab12…"},"name":"电脑","platform":"windows","is_member":true,"last":{…}}
```

### 4.2 文件状态机（`FileState`）

| 状态 | 含义 | 之后可能 |
|---|---|---|
| `Local` | 本机是发送方，源文件有效 | `SourceUnavailable` |
| `Remote` | 未下载、未排队（超过自动下载上限，或被取消） | `Queued`（`download()`） |
| `Queued` | 已排队，等并发名额或首次连接 | `Downloading` / 各等待态 |
| `Downloading` | 正在收字节 | `Done` / 各等待态 / `Failed` |
| `WaitingDirect` | 规则要求等直连（任一方 `SlowFiles::Never`、文件超过共享中转的硬上限、`Offline` 遇到中转，或用户选了"等直连"）；当前在慢速线路（中转或蓝牙）上 | 路径变直连后自动 `Downloading`；只是用户选了"等直连"时，`confirm_relay(true)` 也能让它开始 |
| `NeedRelayConfirm` | 等用户回答"是否走慢速线路（中转或蓝牙）"（同时有 `RelayConfirmNeeded` 事件） | `confirm_relay` 后 `Downloading` 或 `WaitingDirect` |
| `WaitingPeer` | 作者和这条消息的其他接收设备都不在线；自动重试 | 它们上线后自动继续 |
| `Done` | 完整收到且整文件 BLAKE3 校验通过，已改名到最终位置 | 文件不见了再被请求时、`delete_stored` / `cleanup` 后回到 `Remote` |
| `Failed` | 失败（`error_code` 说明原因），可 `download()` 重试。磁盘相关：`too_large`（超过 `max_file_size`）、`insufficient_space`（空间不足，见 11.7） | `Queued` |
| `SourceUnavailable` | 源文件在发送方被改动或删除；或作者和其他接收设备都已不是成员（`error_code = not_member`，5.6）；发送方自己的条目在 `delete_stored` / `cleanup` 删掉保管的副本后也是这个状态（`error_code` 为空） | `Queued`（`download()` 重试，其他接收设备可能有完整副本） |

`FileState::is_active()`：`Queued / Downloading / WaitingDirect / NeedRelayConfirm / WaitingPeer`，即后台有下载任务。

## 5. 方法

除特别说明外，错误都是 `ferrybeam_core::Error`，`err.code()` 给出第 7 节的机器可读码。
下面"错误"一栏只列该方法特有的；任何方法都可能返回 `Storage`、`Io`，关闭后可能返回 `Shutdown`。

### 5.1 本机信息

`fn device(&self) -> Result<DeviceInfo>`
本机 ID、名字、平台、当前使用的中转地址（未连上中转或 `Offline` 策略时为 `None`）、当前监听的直连地址。

`fn relay_connected(&self) -> bool`
此刻是否连着设置所选的中转。`Offline` 策略下、网络重启期间、中转连不上时都是 `false`。开销很小，供界面轮询：
应用每 5 秒查一次，连续 30 秒连不上（且策略不是 `Offline`）就在主界面提示（见 `docs/app.md`）。

`fn rename(&self, name: &str) -> Result<()>`
改本机名字（写一条 `DeviceInfo` 操作，随同步传播，其他设备收到后发 `CircleChanged`）。
错误：`InvalidArgument`（空名）、`TooLarge`（超过 128 字节）。

### 5.2 设备圈

`fn circle(&self) -> Result<Circle>`
圈 ID 与在册成员。每个成员的 `state` 是到它的同步连接当前的路径；`in_sync` 表示"本次连接上双方已互相补发完毕，
且对方已确认持有我的全部操作"。`rtt_ms` 是这条连接当前所选路径的往返时间（iroh 的估计值），给"连接诊断"页显示。

`async fn wait_synced(&self, timeout: Duration) -> bool`
等到"至少连上一个成员，且所有已连上的成员都 `in_sync`"，或超时返回 `false`。**只表示成员账本已同步**，不表示任何消息已送达
（等消息用 `wait_delivered`，5.5）；没有其他成员或都离线时会等满超时。

`async fn remove_member(&self, id: DeviceId) -> Result<()>`
把设备移出圈：为它每一个仍在册的标签各签一条 `MemberRemove`（通常只有一条），截止点是本机已核实的对方日志末尾。立即生效：本机关闭与它的
全部连接并拒绝之后的连接；其他成员同步到后同样处理；被移除的设备得知后先把它所知的告诉一名成员（13.5，通常不到一秒），
然后另起单人新圈并发 `Error{removed_from_circle}`。
**移除是终局的，且永久有效**：被移除的设备回不来，它在截止点之后签的成员操作一律不算数；它发来的消息一律不收；
本机发给它、还没送到的消息全部取消（`cancelled`）。
代价（第 13 节）：它**仍然可以移除别的设备**，直至把整个圈解散——受影响的设备收到 `removed_from_circle`，需要重新配对；
任何设备上的内容都不会被删除。截止点之后由对方拉进来的设备会被一并截掉，所以若某个已连接的成员持有的对方日志比本机长，
本方法先等它同步过来（最多 5 秒），然后**无论如何都按本机已核实的末尾签发**：移除永远不会被拒绝或卡住（上一版的 `NotSynced` 已删除）。
签发后若目标仍是成员，返回 `InvalidState`（不应发生）。`id` 是自己时等同 `leave_circle`。错误：`NotMember`（不是成员，或已经被移除）。

`async fn leave_circle(&self) -> Result<()>`
主动退出：签一条移除自己的操作，进入**离开中**状态（`circle().leaving == true`）。本机留在原来的圈里继续连接各成员，直到**有一名成员
收下这条移除**——以该成员的拒绝帧里出现了这条移除为准（它随日志同步、进信箱，并在之后每次连接时出示）；那时才另起单人新圈，
发 `circle_changed`，并把这条移除再直接投进各成员的信箱一次（换圈后发给旧成员的信箱队列被丢弃）。本方法最多等 4 秒就返回 `Ok`，
没等到时离开在后台继续（重启后也继续）。离开中写的成员操作对原来的圈不算数；离开中不能发送消息（`invalid_state`），也不收消息。
本机已有的消息**全部保留**；本机发出、还没送到的投递在开始离开时全部取消。
离开中可以配对（`pair`，或别的设备用本机的票据）：离开中的设备只能加入对方，配对成功（对方接纳本机）时离开才结束；配对失败时离开照常继续（5.3）。只有自己时是空操作。

### 5.3 配对

**2026-11-19 改：用户不选方向，只有一个入口 `pair`；二维码和文字配对码是两张票据；确认规则见下表。原来的 `join` 已删除。**

一台设备**显示码**（票据），另一台**用码**（扫二维码或粘贴文字配对码，调 `pair`）。票据只负责让两台设备找到对方并证明"用码的那台看到了这个码"；
谁搬进谁的圈由两台设备按各自的状态决定：

| 用码的设备 | 显示码的设备 | 结果 |
|---|---|---|
| 只有自己 | 只有自己 | 用码的加入显示码的 |
| 只有自己 | 已有设备组 | 用码的加入显示码的 |
| 已有设备组 | 只有自己 | **显示码的加入用码的**（反向；用码的那一组其他设备只是多了一名成员） |
| 已有设备组 | 已有另一个设备组 | 不合并。两边都不变，`pair` 返回 `BothInCircles` |
| 两台已在同一组 | | 两边都不变，`pair` 返回 `AlreadyPaired` |

"已有设备组" = 本机的在册成员多于一个。另外两种状态：

- **离开中**（`leave_circle` 之后还没有成员确认）的设备**只能加入对方**（与以前"离开中可以 `join`"一致）：它用别人的码时照常加入；
  它显示码、对方已有设备组时走反向流程加入对方；它显示码、对方只有自己时也是它加入对方（由对方接纳）；两台都在离开中则回 `PairingBusy`。
- **加入中**（还没取到显示自己准入的日志）的设备不参与任何配对：本机调 `pair` 返回 `PairingBusy`，别人用它的码也得到 `PairingBusy`。
- 一台设备同一时刻只参与一次"自己可能搬家"的配对，搬家期间也不接纳别人，否则回 `PairingBusy`（两台设备同时互扫对方的码时，
  至多一边成功，另一边得到 `PairingBusy` 或 `AlreadyPaired`，不会出现"各自搬进对方刚离开的圈"）。`PairingBusy` 都可以稍后原样重试，票据不作废。
- **只有 `PairingBusy` 不消耗票据。** `BothInCircles` / `AlreadyPaired` 的应答会把这张票据用掉（否则持码的人可以反复试探，等出码方变成"只有自己"）；
  出码方同时发 `TicketSpent`，页面立刻换一张新码。这几种拒绝都和密钥错误一样先停 0.5 秒再回。

**设计后果（机主知情）**：只有自己的设备一旦显示码，拿到码的人可以自称已有设备组、不经确认把它拉进自己的组（二维码和文字码都行，
因为搬家的一方不问）。它原有的消息留在本机，不会被带进新组；它会收到 `Paired`（界面提示"已添加某设备"）。

**什么时候问用户（机主 2026-11-19 定稿）。** 判断只在一处：`pair.rs` 的 `needs_confirmation(via, alone)`，输入是"对方怎么来的"
（本机用了对方的码 / 对方用了本机的二维码 / 对方用了本机的文字码）和本机是否只有自己。不需要确认的由核心库自己接纳，应用不代答。

| 票据 | 显示码的只有自己 | 显示码的已有设备组（对方作为新成员加入） | 反向流程 |
|---|---|---|---|
| 二维码 | 不问 | 不问 | 不问 |
| 文字配对码 | 不问 | **在显示码的那台上问一次**（`PairingRequest` → `respond_pairing`） | 不问 |

用码的一方永远不问（在应用里点进"添加设备"再扫 / 粘贴就是同意）；搬家的一方永远不问（只有没有别的设备的才会搬）。

二维码路径上没有人工确认，靠的是：票据一次性、约 60 秒存活、页面关闭即作废、错误计数与来源限额（10.2）、成功后两台设备各一条 `Paired` 事件（界面提示"已添加某设备"）。

`async fn create_pairing_ticket(&self, kind: TicketKind) -> Result<String>`（**2026-11-19 增加参数 `kind`**）
生成票据 `ferrybeam:pair:<base64url>`，内含本机 ID、当前中转地址、最多 8 个直连地址（局域网地址优先）、16 字节一次性密钥、过期时间。
票据的文本格式没有变；**种类只记在出票据的设备上，不在票据里**（用码的一方无从谎报），用于上面的确认规则。

| `TicketKind` | 有效期 | 用法 |
|---|---|---|
| `Qr` | `Tuning::qr_ticket_ttl`（60 秒） | 显示成二维码。页面开着时应用每 30 秒（有效期的一半）换一张；换下来的那张到自己的期限才失效，所以刚换掉的码还能用约 30 秒 |
| `Text` | `Tuning::ticket_ttl`（10 分钟） | "复制配对码"。应用在页面打开时生成，快到期时换新；界面只显示它的开头，末尾（含密钥）不显示（见下） |

两类分开计数，各自最多保留最近 8 张（二维码轮换不会把还有效的文字票据挤掉）；用对一次即作废（即使随后被拒绝或对方中途断开）；
针对某张票据的错误密钥满 5 次，这张票据作废（10.2）。票据只在内存里，进程退出即失效。

**密钥在票据文本的末尾**：密钥和过期时间是编码里最后两个字段，落在最后 `ticket::SECRET_TAIL_CHARS`（48）个字符之内（`ticket.rs` 有单元测试钉住这一点）。
应用显示文字配对码时只渲染开头一小段，末尾至少 48 个字符从不上屏，所以只凭屏幕上露出的部分拼不出可用的票据。

**会等中转，但有上限**：节点启动后要 0.5–3 秒才选定并连上自己的中转；在那之前出的票据只有局域网地址，跨网络配对必然
`pairing_unreachable`。所以本方法先等"已连上中转"，但最多等到**网络开始工作后** `ticket_relay_wait`（默认 5 秒）为止——
"网络开始工作"指节点启动、中转策略变更（端点重建）或最近一次 `network_changed()`。过了这个时刻就立即返回、用当时已知的信息出票据
（没网时票据里就没有中转地址，只能同网配对）。`Offline` 策略下从不等待。已经选定但还没连上的中转也会写进票据。
从没有异步运行时的线程调用用 `node.block_on(node.create_pairing_ticket(kind))`（应用桥接层就是这样做的）。
**票据是机密，不要写日志。** 可用 `ferrybeam_core::ticket::PairingTicket::decode` 解析查看（其 `Debug` 输出已隐去密钥）。

`fn void_pairing_tickets(&self)`（**新增**）
作废本机全部**未使用**的票据（两类都算）。应用在"添加设备"页关闭、**应用离开前台或窗口被隐藏**（进后台、收进托盘 / 菜单栏）时调用，并同时停止轮换；
回到前台且页面还在时重新出码。屏幕上显示过的码不会在没人看着的时候继续有效。
已经出示过票据、正在进行的配对（包括等待用户确认的请求）不受影响。

`async fn pair(&self, ticket: &str) -> Result<()>`（**取代 `join`**）
用对方的票据配对。连接对方 → 出示密钥、本机名字 / 平台、本机能做什么（能加入、能接纳，见 10.2）→ 对方决定谁搬家 →

- 本机加入对方：等对方接纳（文字票据且对方已有设备组时，对方要先问它的用户）→ 收到圈快照和日志 → 采用对方的圈。
  本方法在本机**凭这些日志确认了自己的准入**之后才返回（准入只在签发者的日志上算数，见第 13 节），所以成功返回时成员名单已更新。
  日志没收全而对方已断开时，转由与对方的同步连接补取，`Tuning::join_sync_timeout`（30 秒）内仍不成则放弃：这次加入期间收下的别人的日志被删掉，
  回到单人圈并返回 `PairingInterrupted`。加入过程中进程被杀时，下次启动给同样长的时间，仍不成同样放弃。本机原有的单人圈被放弃；
  本机已有的消息留在本机，**不**发往新圈（新加入的设备也看不到圈里以前的消息）。加入中（`joining`）不能发送、不收消息。
- 对方加入本机（反向）：对方在同一条连接上向本机发来加入请求，本机不问用户直接接纳（写入 `MemberAdd`、发快照和日志），
  对方确认已采用本圈后返回 `Ok`。对方没确认时返回 `PairingInterrupted`，后果与恢复办法同下面"接受之后对方没确认会怎样"。

票据是否过期由**出票据的设备**按自己的时钟判断（二维码票据只活 60 秒，短于两台设备时钟可能相差的量）；本机只在票据按本机时钟已过期 10 分钟以上时不拨号直接返回 `TicketExpired`。
成功后两台设备各发一条 `Paired { device, name }`。
错误：

| 错误 | 含义 |
|---|---|
| `InvalidTicket` | 字符串不是票据 |
| `TicketExpired` | 已过期（对方判断；过期很久的由本机判断） |
| `InvalidArgument` | 这是本机自己生成的票据 |
| `BothInCircles` | 两台设备各自已有设备组，且不是同一组。两边都没有改变；这张票据已被用掉 |
| `AlreadyPaired` | 两台设备已在同一组。两边都没有改变；这张票据已被用掉 |
| `PairingBusy` | 有一台设备正在进行另一次配对，或正在加入 / 离开某个圈而无法参与。两边都没有改变；稍后重试，票据没有被用掉 |
| `PairingUnreachable(原因)` | 用票据里的地址**连不上**对方（`Offline` 策略下票据的中转地址不会被使用） |
| `PairingInterrupted(原因)` | **已经连上**对方，但在配对完成前连接中断（对方退出、断网等）；或反向流程里对方没有确认加入 |
| `TicketRefused` | 对方不认这张票据（密钥错、已用过、已作废——包括对方已关掉"添加设备"页） |
| `PairingRejected` | 对方用户点了拒绝（只可能出现在"文字票据 + 对方已有设备组"） |
| `PairingTimeout` | 对方在 `pairing_response_timeout` 内没有回应（同上） |
| `Protocol` | 对方发来的数据不合法：快照签名不对；或对方的应答与本机的请求不符（例如要求已有设备组的本机搬家——本机拒绝并保持不变） |

`fn pending_pairing_requests(&self) -> Vec<PairingRequestInfo>`
当前等待回答的加入请求（按 `request_id` 升序）。界面启动晚于 `PairingRequest` 事件时用它补读。

`fn respond_pairing(&self, request_id: u64, accept: bool) -> Result<()>`
回答加入请求。`accept = true`：写入 `MemberAdd` 操作并把快照（创始者、本圈全部成员操作、名字）发给对方，随后发 `CircleChanged`。
错误：`NotFound`（请求不存在、已回答、已超时或对方已断开）。
本方法在应答**发出之前**就返回；应答在后台送达，`shutdown()` 会等它（见 2.3）。不需要确认的接纳同样会被 `shutdown()` 等待。

`async fn respond_pairing_wait(&self, request_id: u64, accept: bool) -> Result<()>`
同上，但等到应答的结果明确后才返回。`accept = true`：对方确认已采用本圈后返回 `Ok`（此时对方的成员名单已更新）；
对方断开或 30 秒内没有确认（它要先收完日志）则返回 `PairingInterrupted`。`accept = false`：拒绝发出后返回 `Ok`。错误另有 `NotFound`。

**接纳之后对方没确认会怎样**（`PairingInterrupted`，同时发 `error{pairing_interrupted}` 事件；不需要确认的接纳只有这条事件）：本机已经写入 `MemberAdd`，
成员名单里有对方；对方并不知道，仍在自己原来的圈里。后果仅限于：本机把它显示为离线成员并周期性尝试连接（对方因圈不同而拒绝），
其他成员不受影响；发给"所有设备"的消息会把它写进接收名单并停在 `waiting`，再配对一次之后送达。恢复办法：再配对一次（新票据）
即可恢复正常；或 `remove_member` 撤销（未送到的投递随之取消）。

### 5.4 发送

所有发送方法都带 `to: SendTo`（`docs/p2p-design.md` 第 7 节）：

- `SendTo::All`：在发送那一刻展开成本机认定的全部其他在册成员，写进接收名单，`to_all = true`。之后才加入的设备收不到。
- `SendTo::Devices(列表)`：去重、去掉本机后必须非空；每一台都必须是本机认定的另一台在册成员。界面只用"某一台"或"所有设备"，
  命令行可以选其中几台。

共同的错误：`NoRecipients`（没有其他在册成员，或名单里只有本机）、`NotMember`（名单里有不是在册成员的设备）、`TooLarge`
（接收者超过 64 台）、`InvalidState`（本机正在加入或离开设备圈）。消息、每台接收设备的 `waiting` 投递在同一个数据库事务里写入，
然后发 `timeline_changed`，再交给直接连接（对方在线）或服务端信箱（对方不在线，见第 9 节）。

`fn send_text(&self, text: &str, to: SendTo) -> Result<ItemId>`
错误另有：`InvalidArgument`（空）、`TooLarge`（超过 1 MiB）。超过约 16 KB 的文字不会进离线信箱，只走直接连接（对方离线时唤醒它）。

`async fn send_files(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>>`
每个文件产生一条文件消息；目录递归展开（跳过符号链接和空目录），目录内文件带
`rel_path = "<目录名>/<子路径>/<文件名>"`。一次调用涉及多个文件或任何目录时，所有消息共用一个 `batch_id`，每个文件各有自己的 `stamp`。
**不复制文件**：只记录绝对路径、大小、修改时间，接收设备下载时才读取；届时文件若已改动或删除，条目变为 `SourceUnavailable`。
数据目录里 `files/` 以外的路径（`identity.key`、数据库等）和包含数据目录的文件夹一律拒绝（`InvalidArgument`）；`files/` 下的（转发收到的文件）按相对位置记录，`internal = true`。
手机上用 `send_files_moving`（16.3）。
**会把每个文件完整读一遍**：内容的 BLAKE3 哈希写进签名的消息，接收方不管从谁那里拿到字节都按它校验。所以本方法的耗时
与文件总大小成正比，期间条目还没有出现在时间线上；进度通过 `send_preparing` 事件报告（第 6 节）。接收名单在读文件之前先检查一次
（名单不对时什么都不读），写入时再检查一次。哈希期间文件被改动，表现为之后下载时 `SourceUnavailable` 或 `hash_mismatch`。
返回顺序：按参数顺序，目录内按深度优先（不保证稳定排序，请以 `rel_path` 为准）。
错误另有：`InvalidArgument`（路径不存在、不是文件或目录、路径不是合法 Unicode、空列表、目录里没有文件）、
`TooLarge`（一次超过 10 000 个文件）。

`send_files_to` / `send_files_moving_to` 已删除（由 `to` 参数取代）。

### 5.5 时间线

`fn timeline(&self, scope: Scope, before: Option<ItemId>, limit: usize) -> Result<Vec<TimelineItem>>`
分页读，**新的在前**，按 `(stamp, author)` 排序（所有当事设备看到的顺序相同；离线期间别人发来的消息按它发出的时间插进去，
不一定在最底下）。`scope`：`Everything` 本机持有的全部；`All` 发给"所有设备"的；`With(设备)` 不是发给所有设备、且该设备是作者或接收者的。
`before = None` 从最新开始；翻页时传上一页最后一条的 `id`（不含该条）。`limit` 被限制在 1–500。
撤回和不认识的消息不返回。错误：`NotFound`（`before` 指向的消息本机没有）。

`fn item(&self, id: ItemId) -> Result<Option<TimelineItem>>`
读单条（签名不变）；本机没有（没发给本机、已删除）或不是文字 / 文件返回 `None`。收到 `TimelineChanged { item: Some(id) }` 后用它局部刷新一条。

`fn conversations(&self) -> Result<Vec<Conversation>>`
对话列表：先是"所有设备"（有发给所有设备的消息，或其他在册成员不少于两台时给出），再是每台现在在册、或与本机有过消息
（不算发给所有设备的）的其他设备；按最近一条的时间倒序，没有消息的排在后面、按名字。已移除的设备 `is_member = false`。

`fn delete(&self, item: ItemId) -> Result<()>`
**只删这台设备上的**。本机不再显示这条消息；正在进行的下载被取消并清掉 `.fbpart`（没有任务在跑但留着 `.fbpart` 的也清掉）；
**FerryBeam 保管的这份文件一并删除**；导出过的副本、桌面端发送方的源文件不动；删除时文件正被占用（Windows）就留给下次启动的孤儿清理。
记入本机的"已删除"记录：之后不论这条消息再怎么到达（作者重发、信箱与直连各到一次、服务端重放）都不会再出现。
本机是作者时，还没送到的投递一律取消（不再发出）；已经收到的设备照常保留，它们之间仍可互相提供文件。其他设备不受影响。
错误：`NotFound`（本机没有这条文字 / 文件消息）。

`fn delete_everywhere(&self, item: ItemId) -> Result<Option<ItemId>>`
"从所有设备删除"：先在本机做一遍 `delete`，再给这条消息的其他当事设备（作者和接收者中本机认定仍在册的）发一条撤回
（`Retract`，一条普通消息，走同样的投递、回执、信箱、过期规则，不出现在时间线上）。任何当事设备都可以这样做；撤回只对目标消息的
当事设备发出的有效。收到撤回的设备若持有目标就照 `delete` 删掉；撤回先于消息到达时先保存（每个发出者最多 4096 条、60 天），
消息到达时不保存、记入"已删除"。返回撤回消息的编号（可交给 `wait_delivered`；`item()` / `timeline()` 不返回它）；
没有其他在册的当事设备时等同 `delete`，返回 `None`。撤回的 `stamp` 比目标晚太多（超过 1 秒，即目标"来自未来"）的不保存。
本机是作者时，删除同时停下正在给别人上传的这个文件（审查 H5）。保存的撤回在其发出者确定出圈时丢弃。
错误：`NotFound`、`InvalidState`（本机正在加入或离开设备圈，而还有别的设备要通知）。

`async fn wait_delivered(&self, items: Vec<ItemId>, timeout: Duration) -> bool`
等到这些消息（本机发出的）的每个投递都不再是 `waiting`（已送达、已进对方信箱，或已过期 / 取消），或超时返回 `false`。
别的设备的消息、不存在的 ID 视为已完成。也可以等 `delete_everywhere` 返回的撤回。命令行的一次性命令（发完就退出）用它代替 `wait_synced`。

### 5.6 文件下载

`fn download(&self, item: ItemId) -> Result<()>`
开始或重试下载。立即返回，进度通过事件报告。已有任务在跑时是空操作。小于等于"自动下载上限"的文件在条目到达时已自动调用过。
来源：先找作者，作者不在线或回"来源不可用"时依次找**这条消息接收名单里**其他在线的在册成员（它们本来就该有这个文件）；
不询问名单以外的设备。提供方只把文件给接收名单里的在册成员，对其他请求一律回 `NotFound`（与"没有这条消息"无法区分，10.4）。
无论来源是谁，收完后都按**作者签名的内容哈希**校验，不符即 `hash_mismatch`（转存方无法替换内容）。下载完成后本机向作者回报
（`file_done`；作者不在线就等下次连上时补发），作者据此把投递记为 `fetched`。
所有收到的文件都是发给本机的，到达时一律按"自动下载上限"决定是否立即下载。
**来源都不在了**：作者已不是在册成员（被移除、退出、本机换了圈），且接收名单里除本机外也没有在册成员时，这个文件再也拿不到：
还没下完的条目变为 `SourceUnavailable`、`error_code = not_member`（不会停在 `WaitingPeer`），正在进行的下载停下、`.fbpart` 保留；
`download()` 再试得到同样的结果（返回 `NotMember`，条目不变）。名单里还有别的在册成员时照常向它们要。成员变化、换圈后自动重新判断。
保存位置：`<data_dir>/files/received/<作者 ID 前 16 位>-<stamp>/<清洗后的文件名>`（`rel_path` 的目录结构只在 `export` 时重建），
绝不覆盖已有文件（同一目录里重名才加序号）。开始前（含续传）先检查文件大小和数据目录所在卷的可用空间（11.7）：不满足时条目变为 `Failed`，`error_code` 为 `too_large` 或
`insufficient_space`，同时发一条带条目 ID 的 `error` 事件，并返回同一错误。自动下载走同一检查。
错误：`NotFound`（本机没有这条文件消息 / 已删除）、`InvalidState`（本机就是发送方；或已下载且文件仍在）、`NotMember`（来源都不在了，见上）、`TooLarge`、`InsufficientSpace`。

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

`fn confirm_relay(&self, item: ItemId, allow: bool, line: ConnState) -> Result<()>`

`confirm_relay(item, allow, line)`（2026-11-19 起多了 `line`，公开接口变更）回答 `RelayConfirmNeeded`。`line` 是用户被问到的那条慢速线路
（事件的 `path`，或条目当时显示的 `path`）。

- `allow = true`：这个文件继续走 `line` 这条慢速线路，只对这一条有效。同意了蓝牙之后连接换到中转，会重新发 `RelayConfirmNeeded`
  （`path = relay`），不会自动走中转，反过来也一样。两条线路的同意分别记录、互不覆盖（连接两端可能各在一条线路上，各问各的）。
  答过 `false` 之后还可以再答 `true`。
- `allow = false`：等直连（状态变 `WaitingDirect`，路径变直连后自动开始），不区分线路，并清掉此前的同意；`line` 不使用。
- `allow = true` 的错误：`line` 不是慢速线路 → `InvalidArgument`；`line` 不是下载**最近一次被挡住**的那条慢速线路（没有在下载、还没被挡过，或已经换到另一条慢速线路——
  用户看到问题之后线路变了）→ `InvalidState`，什么都不记录。被挡住时核心库会再问一次，调用方忽略这个错误、等下一次询问即可
  （应用的 `AppController.confirmRelay` 和命令行端的 `download --allow-relay` 都是这样处理的）。
- "最近一次被挡住的线路"在路径变直连后不清除：下载已经改走直连时，对那条线路的 `true` 仍会被接受并记录（无害，只对那条线路有效）。
- 发送方挡住文件时每条线路问一次：发送方从一条慢速线路换到另一条，会就新的线路再发一次 `RelayConfirmNeeded`。
- 发送方因为**自己**所在的线路挡住文件时，询问的是发送方报告的那条线路（它要的就是那条线路的同意），即使接收方自己看到的是另一条。

回答按条目保存；取消下载会清除它。`SlowFiles::Never` 下回答无效（始终等直连），发送方是 `Never` 时同样无效；文件超过共享中转的硬上限时，对中转的同意也无效（见 11.4）。错误：`NotFound`。

### 5.7 设置

`fn settings(&self) -> Settings`
`async fn set_settings(&self, settings: Settings) -> Result<()>`（整体替换；先 `settings()` 再改字段再写回）

| 字段 | 默认 | 说明 |
|---|---|---|
| `relay_policy` | `Default` | 用不用服务器（`Offline` = 不用）。 |
| `slow_files` | `AskAbove(10 MiB)`（`Tuning::default_slow_file_limit`；`NodeConfig::initial_slow_files` 可改初值） | 文件经慢速线路的规则，见 11.4。立即作用于等待中和进行中的下载。数据库键 `slow_files`，值是字节数、`unlimited` 或 `never`（2026-11-19 新增；此前的 `relay_policy = direct_only` 不再识别，读作 `default`） |
| `auto_download_limit` | 桌面 / 命令行 `None`（不限），手机 20 MiB | `Some(0)` = 全部手动。不论取值，`Tuning::max_file_size` 和可用空间检查（11.7）始终生效 |
| `relay` | `Official` | `Official` = 没有选过，即官方中转；`IrohPublic` = iroh 公共中转；`Custom(url)` = 自建中转。选了哪个就用哪个，没有回落 |
| `server_url` | `None` | `ferrybeam-server` 地址（只写 `scheme://host[:port]`，不带路径）。`None` = 没有设置，即官方服务端（`official_services` 为 false 时不用服务端）。改动后后台自动重新登记 |

数据库设置项 `relay`：`Official` 不存（删除该项），`IrohPublic` 存 `iroh_public`，自建中转存地址本身。
`server_url`：未设置时不存，否则存地址。也就是说，从没改过这两项的设备，数据库里没有它们。

改 `relay`，或在 `Offline` 与其他策略之间切换，会**重启网络端点**：所有连接断开后自动重连（会看到 `PeerState` 先 `offline`），
进行中的下载自动续传。从 `Offline` 切出且配置了服务端时，重启前先登记（最多等 `server_register_timeout`）。
错误：`InvalidArgument`（中转地址或服务端地址不合法）、`Network`（重新绑定失败）。

### 5.8 事件与网络

`fn events(&self) -> EventStream`
每次调用得到一个独立的订阅，见第 6 节。

`async fn network_changed(&self)`
通知核心库"设备网络变了"。Android 上 iroh 无法自己感知网络切换，平台层应在连接变化回调里调用。
内部调用 iroh 的 `Endpoint::network_change()` 重新探测网络，并立即重试所有离线成员；`create_pairing_ticket` 等中转的时间窗从此刻重新计算；配置了服务端时还会立即读一次信箱、
立即重试未完成的登记和待投递队列（不等退避）。随时可调，多调无害。

### 5.8a 蓝牙

蓝牙（BLE）是又一条路：两台设备都没有网络但离得近时，配对、同步、文字和文件都能走它。完整契约见 `docs/ble-design.md`；
平台只负责搬运数据块，认人、分片、流控、选路都在核心库。只在 `NodeConfig.enable_ble` 打开时生效。

`fn ble_attach(&self, driver: Arc<dyn BleDriver>)`
平台接上驱动。再次调用即替换，旧链路全部作废（核心库自己清空链路表，不等 `LinkDown`）。之后核心库按需发 `Start{scan}` / `Stop`。

`fn ble_detach(&self)`
摘掉驱动，链路全部作废；若正在运行先发 `Stop`。`shutdown` 会自动做这一步。

`fn ble_event(&self, event: BleEvent)`
平台上报事件，立即返回。对已不存在的链路的 `LinkDown` / `Chunk` / `Sent` 静默忽略。

`BleDriver::command(BleCommand)` 不得阻塞；核心库从自己的任务里按顺序调用它，不持锁，驱动可以在里面同步回调 `ble_event`。

行为：
- 何时运行：已接驱动且（有未过期的配对票据 / 正在加入的主机、没有活会话的成员、会话走蓝牙的成员中有还没有认出链路的）时 `Start`，否则 `Stop`；已有认出的链路就不再为它扫描。一对设备只留一条链路（发起方是设备 ID 较小的一方的那条）。
- `BleCommand::Start { scan: bool }`：`scan: false` 只广播（停止扫描，已有链路保留）。有票据、正在加入、走蓝牙的会话断了链路时始终 `scan: true`；
  只为没有活会话的成员开蓝牙时一直广播、分段扫描（找人开始后一直扫 `Tuning::ble_scan_continuous`，之后按 `ble_scan_window` /
  `ble_scan_period` / `ble_scan_slow_after` / `ble_scan_slow_period` 的窗口扫），出票据、开始加入、`network_changed`、
  蓝牙重新可用、接上驱动、或有成员新失去会话 / 链路时从头开始。细则见 `docs/ble-design.md` 第 4 节。
- 选路：局域网 / 打洞直连 > 中转 > 蓝牙。走蓝牙时 `ConnState` 是 `Bluetooth`（2026-11-19 起；它和中转一样是慢速线路，文件的确认规则同样适用，见 11.4）；
  日志里路径名为 `ble`。
- 加入：票据没有可用地址但蓝牙可用时也可以加入；蓝牙和网络同时尝试，谁先连上用谁。蓝牙一侧多等 10 秒（扫描、连接、认人）。

### 5.9 服务端：推送与信箱

`async fn set_push_token(&self, token: Option<String>) -> Result<()>`
保存（`None` 或空串 = 清除）本机推送令牌，并在后台重新登记（`PUT /v1/device` 带完整状态）。令牌**总是**被保存；
没有配置服务端（或用了自定义 `offline_delivery`）时返回 `Unsupported`，之后一旦设了 `server_url` 就会用上已保存的令牌。
`Offline` 策略下只保存，等策略允许访问服务端时再登记。错误：`InvalidArgument`（超过 4096 字节或含空白字符）、`Storage`、`Unsupported`。

`async fn handle_push(&self, payload: &str) -> Result<()>`
处理一条推送。`payload` 是 FCM `data` 映射转成的 JSON：`{"t":"mail"|"wake","from":"<64 位十六进制>","p":"<信封 Base64，可无>"}`
（即 `ferrybeam_api::types::PushPayload`）。依次：有内嵌信封就立即解开并应用（新消息马上出现在时间线）→ 立即拨号发送方 →
读信箱直到读空并逐页确认（await 到读完为止，受请求超时约束）。读信箱失败不算错误（后台会重试），解不开的信封跳过。
`Offline` 策略下只处理内嵌信封。错误：`InvalidArgument`（不是这个形状的 JSON）、`Unsupported`（没有配置服务端）。

`fn server_status(&self) -> ServerStatus`（新增）
内置服务端客户端的状态，见第 4 节。可用于界面上的"已连接服务端 / 待投递 N 条"提示。

`fn ingest_envelope(&self, envelope: &[u8]) -> Result<bool>`
解开一个发给本机的信箱信封（版本 3，10.5），把里面的账本操作交给成员账本、把消息按接收规则（10.1a）处理，返回其中是否有**新的账本操作或新消息**。
每一项各自验签，验不过的只丢弃那一项。账本操作接不上作者日志时先等待（11.3）；消息不需要按顺序，到了就显示。
重复、乱序、与直接连接交叉到达都安全，每条消息只出现一次。信箱里不回执。内置客户端读信箱时用的就是它；一般不需要直接调用。
错误：`Crypto`（不是发给本机的 / 被篡改 / 版本未知 / 里面没有一项验得过）、`TooLarge`（超过 16 KB）、
`NotMember`（没有一项能收下，且是因为发送者：作者不是成员、不是本圈的、不是发给本机的，或作者已被移除且操作在截止点之后）。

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
| `timeline_changed` | `item: Option<ItemId>` | 消息新增（本机发的也触发）、被删除或撤回、文件状态变化、**投递状态变化**（本机发出的消息）。只涉及一条时带 `item`（投递状态一次变化不超过 32 条时逐条发）；批量变化（多条同时到达、换圈）为 `None`。 | 有 `item` → `item(id)`（`None` 表示它已不在本机）；否则重读 `timeline` / `conversations` |
| `circle_changed` | — | 成员加入、被移除、退出、改名、设备信息（平台 / 中转地址）更新；本机加入或离开某个圈。 | 重读 `circle()` 和 `device()` |
| `peer_state` | `device, state` | 到某成员的同步连接建立、断开、路径在直连、中转、蓝牙之间切换。从直连掉到慢速线路（中转或蓝牙）要持续 3 秒才上报（更短的抖动不报）；升回直连和断开立即上报。 | 更新该设备的连接标记 |
| `send_preparing` | `send_id, files_done, files_total, bytes_done, bytes_total` | `send_files` / `send_files_moving` 正在读文件算内容哈希（条目要等算完才出现）。每次调用：开始时一条，期间约每 0.2 秒一条，结束时一条（`bytes_done == bytes_total` 且 `files_done == files_total`）。`send_id` 区分并发的多次调用。调用失败时没有结束那一条。 | 显示"正在准备发送"进度；`send_files` 返回即结束 |
| `upload_progress` | `upload_id, item, peer, state, bytes_sent, total, path` | 本机向别的设备提供文件：开始时一条（`sending`），有字节流动时约每 0.5 秒一条，结束时一条（`done`：对方收完；`aborted`：连接中断、对方取消、源文件变了——对方可能稍后回来续传，届时是新的 `upload_id`）。 | 显示上传进度；配合 `uploads()` 决定是否保活 |
| `paired` | `device, name` | **2026-11-19 新增**。本机参与的一次配对完成了：`device` 与本机已在同一个圈里（无论谁用了谁的码、谁搬的家）。两台设备各发一次；圈里其他成员只收到 `circle_changed`。接纳了对方但对方没确认时不发（发 `error{pairing_interrupted}`）。 | 提示"已添加某设备"；"添加设备"页可以关掉 |
| `ticket_spent` | `kind`（`qr` / `text`） | **2026-11-19 新增**。本机显示的一张码提前失效了：被用掉（无论结果是配对成功、被拒绝还是在等确认），或因错误密钥被作废。到期和 `void_pairing_tickets` 不发。 | "添加设备"页换一张这一类的新码 |
| `pairing_request` | `request_id, device, name, platform` | 有设备出示了本机的**文字**票据，而本机已有设备组：等待用户确认（其余情况核心库自己接纳，不发本事件，见 5.3）。 | 弹确认框 → `respond_pairing` |
| `transfer_progress` | `item, state, bytes_done, total, path` | 下载每次状态变化各一条；`Downloading` 期间约每 200 毫秒一条；完成时一条 `state = done`。`path` 是传输连接当前路径（`direct` / `relay` / `bluetooth`），没有连接时 `offline`；`done` 时是最后使用的路径。 | 更新进度条与"直连 / 中转"标记 |
| `relay_confirm_needed` | `item, size, path` | `path` 是哪条慢速线路（`relay` / `bluetooth`，2026-11-19 新增字段）；等待期间慢速线路换了一条（中转换成蓝牙或反过来）会再发一次。`Default` 策略下（蓝牙在 `Offline` 策略下也一样），大于等于阈值的文件要走慢速线路（下文说"中转"的地方对蓝牙同样成立）（依据是接收方**或发送方**任一侧看到的路径，见 11.4）。路径在中转上**连续停留** `relay_grace`（默认 15 秒）之后才发；在那之前条目先显示 `waiting_direct`（等待超过 1 秒才显示），期间不收文件字节。每次进入该等待状态发一次（传输中途路径从直连掉到中转并持续超过 `relay_grace` 也会发）。 | 询问用户 → `confirm_relay` |
| `error` | `code, message, item: Option<ItemId>, device: Option<DeviceId>` | `device`（新增）：事件涉及的设备，`member_forked` / `not_recognized` 时给出完整 ID，其余为 `None`（JSON 为 `null`）。后台失败：下载失败（带 `item`）、源文件不可用（发送方和接收方各自触发）、本机被移出设备圈（`removed_from_circle`）；本机接受的设备没有确认加入（`pairing_interrupted`，见 5.3）；离线投递被服务端拒绝（`mailbox_full`、`mailbox_forbidden`、`too_large`：`item` 是受影响的那条消息，`device` 是接收设备；同一接收方同一原因只报一次，直到再次投递成功）。 | 按 `code` 显示本地化文案；`message` 是英文，仅供日志 |
| `storage_warning` | `total_bytes, volume_free, over_limit, low_space` | 每次下载完成、`delete_stored`、`cleanup` 之后检查；`over_limit`（占用超过 `storage_warn_used`）或 `low_space`（剩余少于 `storage_warn_free_percent`）从假变真时发一次，条件解除后再满足会再发。**启动时不发**（还没有订阅者）：界面启动时自己读 `storage_usage()`。 | 提醒用户清理（设置页"存储空间"） |
| `lagged` | `missed` | 见上 | 重读全部状态 |

发送方的进度见 `upload_progress` 和 `uploads()`（接收方拉取，发送方被动提供字节，所以它是按"每条传输流"而不是按条目报告的）。

## 7. 错误码

`Error::code() -> ErrorCode`，`ErrorCode::as_str()` 是稳定的 snake_case 名字，界面按它做本地化；`Display` 文本是英文，只适合日志。

| code | 来源 | 含义 |
|---|---|---|
| `invalid_argument` | 调用 | 参数不合法（括号里带说明） |
| `invalid_ticket` | `pair` | 票据字符串无法解析 |
| `ticket_expired` | `pair` | 票据过期 |
| `ticket_refused` | `pair` | 对方不认票据（密钥错 / 已用 / 已作废，含对方关掉了"添加设备"页） |
| `pairing_rejected` | `pair` | 对方用户拒绝 |
| `pairing_timeout` | `pair` | 对方未在时限内回应 |
| `pairing_unreachable` | `pair` | 连不上票据里的设备 |
| `pairing_interrupted` | `pair`、`respond_pairing_wait`、事件 | 已连上，但配对完成前连接中断；或（接纳的一方）被接纳的设备没有确认加入 |
| `both_in_circles` | `pair` | **2026-11-19 新增**（取代 `already_in_circle`，后者已删除）。两台设备各自已有设备组，无法配对；两边都没有改变 |
| `already_paired` | `pair` | **2026-11-19 新增**。两台设备已在同一组 |
| `pairing_busy` | `pair` | **2026-11-19 新增**。有一台设备正在进行另一次配对，或正在加入 / 离开某个圈；稍后重试 |
| `not_member` | 多处 | 设备不是成员（发送时：名单里有不是在册成员的设备） |
| `no_recipients` | 发送 | 没有可发的设备：本机还没有其他在册成员，或名单里只有本机 |
| `not_recognized` | 仅事件 | 一名在本机看来在册的成员拒绝了本机，而本机拿到的证明解释不了原因：两边的成员名单不一致（例如本机的准入挂在一个无法核实的截止点之下）。每 10 分钟最多报一次。恢复办法：退出后重新配对 |
| `log_rewound` | 仅事件 | 另一台设备持有的本机日志比本机自己的长：数据目录是从旧的副本恢复的。继续写会对已用过的位置签出不同的操作（被别人当成分叉，本机名下的准入随之作废）。应提示用户删除数据目录后重新配对。只报一次 |
| `member_forked` | 仅事件 | 发现一名在册成员对自己日志的同一位置签了两条不同的操作（给不同设备看了不同的日志）。它不守规矩，应提示用户移除它；`message` 里有设备 ID 前 8 位。移除之后它名下的准入全部作废 |
| `not_found` | 多处 | 条目 / 请求不存在 |
| `invalid_state` | 多处 | 当前状态不适用该操作 |
| `data_dir_locked` | `start` | 数据目录被另一个运行中的实例占用 |
| `too_large` | 发送 / `download` / 事件 / 条目 | 文字、名字、文件数量、接收者数量（64）超限；文件超过 `Tuning::max_file_size`（条目 `Failed`）；事件里表示服务端拒收了一个信封（账本操作出队；消息改为只等直接连接） |
| `source_unavailable` | 事件 / 条目 | 源文件被改动或删除 |
| `hash_mismatch` | 事件 / 条目 | 收到的文件与条目作者签名的内容哈希不符（自动重试一次后仍失败）。来源可能是损坏的，也可能是恶意的 |
| `insufficient_space` | `download`、`export`、事件 / 条目 | 数据目录（`export` 时是目标目录）所在卷的可用空间不够（要留出 11.7 的余量），或写入中途卷满了。`.fbpart` 已删除；腾出空间后 `download()` 重试 |
| `key_protector` | `start` | 密钥保护器包裹 / 解包失败，或密钥文件损坏 |
| `storage` | 任意 | 数据库错误；`start` 时也表示数据库布局与当前版本不一致（需删除数据目录） |
| `io` | 任意 | 文件系统错误（无权限、数据目录或导出目标不可写）；下载时磁盘满报 `insufficient_space` |
| `network` | 多处 | 绑定端口失败、连接失败 |
| `protocol` | 多处 | 对端发来不合法的数据 |
| `crypto` | 信封 | 解密或签名校验失败 |
| `unsupported` | `set_push_token` / `handle_push` | 没有配置服务端 |
| `shutdown` | 任意 | 节点已关闭 |
| `removed_from_circle` | 仅事件 | 本机被其他成员移出设备圈 |
| `no_source` | 预留 | 暂未使用 |
| `mailbox_full` | 仅事件 | 接收方的服务端信箱满了；这些消息 / 操作留在队列里，10 分钟后再试（对方上线后经直接连接送达） |
| `mailbox_forbidden` | 仅事件 | 服务端**持续**拒绝向该成员投递超过 `mailbox_refused_report_after`（默认 10 分钟）：对方未登记，或对方的 `allow` 里没有本机（例如本机已被移除而自己还不知道）。只报一次；不清队列，继续按退避重试 |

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

**投递**：只投递本机**自己写的**东西，有两种：

- **消息**（`docs/p2p-design.md` 6.3）：每条消息对每台接收设备各有一个投递状态（4.1）。对方当时没有连接、消息封装后不超过服务端给的
  信封上限（默认 16 KB）时，约 300 毫秒后把发给同一台设备的多条（连同排队的账本操作）合并成尽量少的信封投递；服务端收下（201）
  → `mailed`。之后对方连上来，本机照常经直接连接重发仍未确认的消息，对方去重后回执 → `delivered`。所以"已送达"总是由对方设备亲自确认的。
  装不进信封的（超过约 16 KB 的文字）不走信箱，改为唤醒对方，等直接连接（停在 `waiting`，可能过期）。
  `waiting` 超过 `Tuning::delivery_ttl`（30 天）→ `expired`，不再重试；`mailed` 不过期。对方确定不再是成员 → `cancelled`；
  对方只是暂时"待定"（11.3）→ 不投信箱、不取消，保持 `waiting`，它恢复在册后照常送达（不恢复则按 30 天过期）。
- **账本操作**（成员变更、设备信息）：同以前，对每个当时未连上的在册成员写入数据库里的待发队列（`outbox` 表）。对方经直连同步确认
  收到（会话里对方确认的版本向量覆盖了该操作）、条目超过 7 天、接收方不再是成员时出队。

两者共同的规则：
- 成功：账本操作出队、消息变为 `mailed`。对方之后通过直接连接拿到同一操作 / 消息也不会重复。
- 对方当前连着时不投递，经直接连接送达。
- `rate_limited`：所有服务端请求暂停到 `Retry-After`（没有时 30 秒），之后继续。
- 网络错误、5xx、超时：留在队列，按退避重试；`network_changed()` 立即重试。进程重启后队列还在。
- `mailbox_full`：该接收方暂停 10 分钟，发一次 `mailbox_full` 事件（`item` 是受影响的消息，`device` 是接收方）。
- `forbidden` / `not_found`（接收方）：最常见的原因是对方刚配对 / 成员刚变化、还没重新登记（例如手机配对完马上进了后台）。
  **不清队列**，对该接收方按 30 秒起、翻倍、封顶 5 分钟（同时不超过 `server_retry_max`）的退避持续重试，直到投递成功、对方直连确认、
  对方不再是成员或过期。持续被拒超过 `mailbox_refused_report_after`（10 分钟）才发一次 `mailbox_forbidden` 事件，之后照样重试。
- `too_large`：多项的信封则把本地信封上限减半后重打包；单项则账本操作出队、消息改为只等直接连接，并发 `too_large` 事件。
- 主动退出设备圈（`leave_circle`）时的那条退出操作直接投递一次，不进队列。

**取信**：启动后（登记成功后立即）、`handle_push`、`network_changed()` 后，以及运行期间每 `mailbox_poll_interval`（默认 60 秒）读一次。
每页 100 个，逐个 `ingest_envelope`，每页处理完 `ack` 到最后一个 id，`more` 为真就继续。解不开、全部验签失败、发送者不是成员、Base64 错误的信封
**跳过并一并确认掉**，不会卡住后面的；只有本地数据库 / 磁盘错误会停下（不确认，稍后重读）。

**唤醒**（`POST /v1/wake/{对方}`）：本机开始下载一个文件而作者离线时（手动 `download` 或自动下载），以及有装不进信封的消息 / 操作要给离线设备时。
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

`NodeConfig::offline_delivery = Some(..)` 时内置客户端完全不启用，核心库只按第一阶段的方式调用 `deliver`（每个新的账本操作对每个离线成员、
每条新消息对每个离线接收者立即一次，各装一个版本 3 信封，30 秒超时，不重试，不合并；消息投递成功记为 `mailed`）。这条路径只给测试和实验用；内置客户端没有通过这个接口实现，因为 `DeliveryError` 表达不了 `Retry-After`
等信息，而改它会破坏现有接口。

## 10. 线上协议摘要（写协议测试工具时用）

三个 ALPN，常量在 crate 根：`ALPN_PAIR = "ferrybeam/pair/4"`、`ALPN_SYNC = "ferrybeam/sync/3"`、`ALPN_XFER = "ferrybeam/xfer/3"`
（去掉 `learned` 起都是 `/3`；配对在 2026-11-19 改为 `/4`，见 10.2：旧版本的设备连不上，而不是半通不通）。
帧格式：4 字节大端长度 + 一条 Protobuf 消息（`ferrybeam_core::proto` 里的类型，字段号是线上契约，只增不改）。
帧长上限：配对 256 KiB、同步 8 MiB、传输控制帧 4 KiB。

### 10.1 操作（成员账本）

`SignedOp { payload, signature }`，`payload` 是编码后的 `OpPayload { author(32), seq, timestamp, prev(32), body }`，
签名是作者对 `"ferrybeam/op/2\0" || payload` 的 Ed25519 签名；操作的哈希是 `BLAKE3("ferrybeam/op-hash/1\0" || payload)`。
`prev` 是同一作者上一条操作的哈希（`seq = 1` 时全零），所以每个作者的日志是一条哈希链。保存和转发时原样保留 `payload` 字节。
`body` 三种：`MemberAdd{circle_id, device, name, platform, auth(32)}`、
`MemberRemove{circle_id, device, auth(32), tags[](32，**恰好一个**), cutoff_seq, cutoff_hash(32)}`、`DeviceInfo{name, platform, relay_url}`。
（字段号 10、11、12——原来的文字、文件、删除——保留不用，收到时按"不认识的 body"处理。）
`OpPayload` 的字段 5（原来的 `learned`）已退役，保留不用。不认识或超限的 `body`（以及没有 `body`）照常保存和转发，但没有本地效果；
本机不写没有 `body` 的操作。
`MemberRemove` 的 `tags` 不是恰好一个时按"不认识的 body"处理（有多个标签的设备用多条移除）。

接收规则：一条操作只有**接在本机已核实的该作者日志末尾**（`seq = 已有长度 + 1` 且 `prev = 末尾哈希`）才生效；
否则进等待区（没有任何效果，也不转发，上限见 11.1），接上之后按顺序生效。
对一个已经持有的位置收到另一条签名有效的不同操作，是"分叉证明"。已出圈作者的操作另有规则，见 13.4。

### 10.1a 消息

```
SignedMsg { payload: bytes, signature: bytes(64) }
签名 = Ed25519(作者私钥, "ferrybeam/msg/1\0" || payload)
MsgPayload {
  1  circle_id   bytes(16)            // 发出时所在的圈
  2  author      bytes(32)
  3  stamp       uint64               // 作者的混合逻辑时钟；(author, stamp) 是消息的身份
  4  recipients  repeated bytes(32)   // 1–64 个，升序、无重复、不含 author
  5  to_all      bool                 // 只影响显示和对话归属
  10 Text    { text }                                      // 上限 1 MiB
  11 File    { name, size, mime, batch_id, rel_path, blake3(32) }
  12 Retract { target_author(32), target_stamp }
}
```

保存和核对时原样保留 `payload` 字节。不认识的 `body`：确认但不保存、没有本地效果。已知种类的字段超限（名字过长、没有内容哈希、空文字……）：签名校验即失败，按第 1 步处理。

**接收规则**（不论来自直接连接还是信箱，按顺序，任一步不过就丢弃）：1. 签名后的 `payload` 不超过上限（文字 1 MiB + 256 KiB，其余 64 KiB）、
能解码、`recipients` 合规；2. 签名有效；3. `circle_id` 是本机当前的圈，且本机不在"加入中""离开中"；4. 作者是本机认定的在册成员、不是本机；
5. 本机在 `recipients` 里；6. **直接连接上**作者必须是这条连接的对端（信箱没有这一条）；7. `(author, stamp)` 在本机的"已删除"记录里 →
不保存，回"已收到"；8. 已经保存过：内容相同 → 回"已收到"，不同 → 忽略、记警告、回"拒收"；9. 保存并生效（撤回见 5.5 `delete_everywhere`）。
第 1–6 步不过：直接连接上回"拒收"，信箱里跳过并确认掉；但原因只是暂时的（本机正在加入，或作者只是"待定"）时**不回应**，
作者稍后重发（审查 L1）。`recipients` 里有本机不认识或已移除的设备不影响接收，但对话列表只列本机见过名字的设备，
不认识的接收者名字为空（审查 L3）。收到消息时本机时钟跟进对方的 `stamp`。

### 10.2 配对

**2026-11-19 改（ALPN `ferrybeam/pair/4`，与旧版本不兼容，发布前不做兼容）：`PairRequest` 增加 `invite`、`grouped`；`PairStatus` 增加 `Reversed`、
`BothInCircles`、`SameCircle`、`Busy`。票据（`PairTicket`）的格式没有变。** 下文"用码方"= 扫 / 粘贴了票据、发起连接的设备，"出码方"= 生成票据的设备。

用码方按票据拨号（连接按设备公钥建立，对端就是票据里的那台），开一条双向流，发
`PairRequest{secret(16), name, platform, invite, grouped}`（出码方最多读 4 KiB）：

- `secret`：票据的一次性密钥。
- `invite`（16 字节，或空）：用码方**能接纳对方**时给出的一次性邀请密钥（每次 `pair` 新生成，只在内存里、只对这一条连接有效）；
  用码方正在离开某个圈时为空（它只能加入）。
- `grouped`：用码方已有设备组——它不搬家，只能接纳（此时 `invite` 必有）。

出码方先验密钥（规则见下），再按双方状态决定（`pair.rs` 的 `plan`）：

| 出码方 \ 用码方 | 只有自己（`invite` 有，`grouped` 否） | 已有设备组（`grouped`） | 离开中（`invite` 空） |
|---|---|---|---|
| 只有自己 | 接纳对方 | 回 `Reversed`，加入对方 | 接纳对方 |
| 已有设备组 | 接纳对方（按 5.3 的规则决定是否先问用户） | `SameCircle`（对方是本圈在册成员）或 `BothInCircles` | 接纳对方（同左） |
| 离开中 | 回 `Reversed`，加入对方 | 回 `Reversed`，加入对方 | `Busy` |
| 加入中 | `Busy` | `Busy` | `Busy` |

- **接纳对方**：与以前相同。出码方回 `PairResponse{status=Accepted, circle_id, members[], add_op, founder(32)}`，随后在同一条流上按 10.3 的补发格式
  发送全部日志和凭证（`SyncFrame`，以 `backlog_done = true` 的 `Ops` 帧结束）。用码方发完请求后不结束自己这一侧的流；存好圈子和日志后才结束它
  （FIN，不带数据），等对方确认收到（流数据全部被确认）后再以代码 0 关闭连接。接纳方读到这个 FIN 即算对方已确认（代码 0 的关闭也算）。
- **反向（`Reversed`）**：出码方在第一条流上回 `PairResponse{status=Reversed}` 并结束这条流，然后在**同一条连接**上自己开第二条双向流，
  发 `PairRequest{secret = 刚收到的 invite, name, platform, invite 空, grouped 否}`——就是一台设备加入另一台时发的那个请求，
  只是密钥换成邀请。用码方在这条流上按"接纳对方"的流程应答（`Accepted` + 日志），出码方按加入方的流程采用、确认。
  两边跑的是同一份加入 / 接纳代码（`ask` + `adopt` / `admit`），`MemberAdd` 的写入、日志传输、确认都没有第二套实现。
- 其余状态（`BothInCircles=7 / SameCircle=8 / Busy=9`）：什么都不改。**只有 `Busy` 把票据放回可以再用**（暂时的忙；若其间页面关闭作废过票据、
  或票据已到期，则不放回）；`BothInCircles` / `SameCircle` 把票据用掉——它们透露了出码方的状态，放回就能被反复试探。三种都先停 0.5 秒再回。
- **时限**（持码的对端不能长期占住本机的配对名额）：发请求（开流 + 写帧）10 秒；反向流程里出码方等接纳应答 10 秒（用码方不问用户，立即回）；
  接纳方发送快照和日志合计 `join_sync_timeout`（30 秒）；写终态帧 3 秒。超时即关闭连接、释放名额，返回 `PairingInterrupted` / `PairingTimeout`（可重试）。

**用码方对应答的检查**：已有设备组的用码方收到 `Accepted`（要它搬家）→ 视为协议错误，关闭连接，本机不变；没给邀请的用码方收到 `Reversed` → 同样。
反向流程里用码方接纳对方的条件是全部满足：请求来自**它自己拨出的、对端公钥等于票据里设备 ID 的那条连接**上对方新开的流；
在用码方收到 `Reversed` 之后 10 秒内到达（邀请因此最多存活到那时：等第一条应答最多 `pairing_response_timeout` + 20 秒，再加这 10 秒）；`secret` 与这次 `pair` 生成的邀请逐字节相等（常数时间比较）；请求不带 `invite`、`grouped` 为否。
不满足就回 `Refused` 并以 `Protocol` 结束。邀请不进入本机的票据表：别的设备、或同一设备经另一条连接出示它，走的是普通的验密钥流程，按"密钥不对"被拒。

`status`：`Accepted=1 / Rejected=2 / Refused=3 / Expired=4 / Timeout=5 / Reversed=6 / BothInCircles=7 / SameCircle=8 / Busy=9`。

**出码方验密钥的规则（两类票据、正向反向都一样）**：同时处理的配对连接最多 16 条，多出的直接关闭；每台设备同时最多占 2 条配对连接；
连接建立后 5 秒内没有发来请求帧就释放。票据一次性：密钥对上即从票据表里取走。过期的票据回 `Expired`（过期 10 分钟内还认得出，之后按不存在回 `Refused`）。
错的密钥按票据计数：密钥前 4 字节与某张票据相同（针对这张票据的猜测）才计入该票据，满 `pairing_max_failures`（5）次这张票据作废；
与任何票据都对不上的猜测不作废任何票据，而记在来源设备上，同一设备 10 分钟内 5 次后在窗口剩余时间内一律回 `Refused`（即使密钥正确）。
回 `Refused` 前停 0.5 秒。票据按种类各留最近 8 张；`void_pairing_tickets` 清空全部未用票据。

加入的一方只从应答里取圈 ID、创始者和显示用的名字，**成员名单完全由自己从日志求值**：从创始者的日志开始，日志上的准入使被加入者的日志
可以接着核实，逐层展开；`add_op` 只有出现在接纳方的日志里才使本机成为成员。在此之前本机处于"加入中"：只把自己和接纳方当作可连接的对象，
不能签发准入。（上一版的 `membership` / `vouched` / `forks` 字段已删除：不再有任何"担保"。）成员模型（第 13 节）没有任何改动。

### 10.3 同步

拨号方开一条双向流。双方各发 `SyncFrame::Hello{circle_id, vv[], proof?, instance, removals[]}`（鉴权前读取，上限 320 KiB）：
`vv` 是每个作者"已核实日志的长度"和**该位置的哈希**（`VvEntry{author, seq, tip(32)}`，最多取 2048 条；已出圈的作者只算到截止点，
还没同步到截止点时报已有的长度，本机持有的链与截止点对不上时报 0）；`proof` 是把自己加进圈的那条 `MemberAdd`；
`removals` 是一组**凭证**（`OpBatch`，见 13.3，合计不超过 128 KiB）：自己签过且起了作用的移除；本机"离开中"时**排在最前面**的是
说明本机为何出圈的凭证和移除自己的那条，所以它们不会被大小上限截掉。接受方对每个来源设备每 10 分钟最多验 20 000 条握手里带来的操作，
超出的不看。接受方的判定：

1. 圈不同 → `Reject{CircleMismatch}`；若本机曾离开对方的圈，附上离开结束时按旧圈保存的说明（为何出圈的凭证和移除自己的那条，
   最多保留 16 个旧圈），没有时附上本机移除自己的那条操作。
2. 对方是成员 → 接受。
3. 对方不是成员 → 先取好要给它的说明，再把它带来的凭证按第 13 节摄入（不进任何日志，也不进等待区）。然后：
   若它出示的准入由一个在册成员签署、而本机持有的该成员日志还没到那个位置 → **只收不发**：回一个只含圈 ID 和该签发者日志长度的 `Hello`
   （不透露别的设备、日志长度和移除），只收对方发来的该签发者的日志并回只含这一项的 `Have`（受等待区配额约束），一旦该准入出现在
   已核实的日志上、对方成为成员，就以关闭码 6 结束，对方立即重连；
   30 秒内没有成为成员则按非成员关闭。其余情况 → `Reject{NotMember, proofs[]}`。
   `proofs` 是一组凭证和分叉证明：若本机在它出示的准入所在的位置持有另一条操作，先是这两条操作（分叉证明）；然后是针对它的标签、
   以及它的准入链上各个标签的移除凭证（每个都完整；与它自己相关的排前面）；最后是这些标签所属设备的分叉证明。
   按整组装帧，合计不超过一帧的一半（4 MiB）。拨号方读拒绝帧的上限与普通同步帧相同（8 MiB）。

收到 `Reject`：把 `proofs` 按同样的规则摄入。它们若使本机出圈，本机进入"离开中"并发 `removed_from_circle`（13.5）。本机已在离开中、
对方在册、而 `proofs` 里出现了本机持有的、说明本机为何出圈的某条移除时，离开结束；拒绝帧里没有这样的移除则什么也不证明，离开继续。
若摄入后本机仍认为自己在册、对方也在册，说明两边名单不一致而本机无从核实，发 `Error{not_recognized, device}`。

握手之后双方各自：先发**凭证帧** `Certs{groups[]}`（每组是一个凭证或一组分叉证明，从不拆开，按 1 MiB 左右装帧，不设条数上限）；
再按作者把对方缺的操作按日志顺序发过去（已出圈的作者只发到截止点）；再发一遍凭证帧；最后一帧 `Ops` 带 `backlog_done = true`。
然后实时转发新操作，凭证有变化时整组重发。收到 `Ops` 后回 `Have{vv[]}`（`resync = true` 请求对方重发，
只在本机认定新成员或签发移除前等对方日志时发出）。若对方的 `vv` 显示它持有的本机日志比本机自己的长，发 `Error{log_rewound}`。任一方从对方的 `vv` 里发现"同一作者同一位置，对方的哈希与本机持有的不同"，就把本机持有的那条操作发过去
（每个位置每次会话一次）：对方由此拿到分叉证明并记录，随凭证帧传播。

同一对设备间出现两条连接时的规则（`instance` 是 16 字节，节点每次启动随机生成）：

1. 新连接的 `instance` 与现有会话记录的不同 → 对方重启过，现有会话是残留，直接换成新连接。
2. 否则保留"ID 较小的一方拨出"的那条；拨号方相同时新的取代旧的。
3. 按第 2 条新连接本该被拒绝时，先在旧会话上发 `Ping{nonce}`：2 秒内旧会话上收到任何帧（对方应回 `Pong{nonce}`）才拒绝新连接
   （关闭码 2）；否则认定旧会话已死，换成新连接。这样对端崩溃重启或切换网络后不必等 QUIC 空闲超时（约 30 秒）。

**消息**（`docs/p2p-design.md` 6.2、13.2）：双方都发出 `backlog_done` 之后，各自把本机发给对端、状态为 `waiting` / `mailed` 的消息按 `stamp`
顺序发过去，连接保持期间新写的消息立即发：

```
Msgs    { repeated SignedMsg msgs }                         // SyncFrame 字段 8；一帧不超过 8 MiB、1024 条
MsgAcks { repeated MsgAck { author(32), stamp, state } }    // SyncFrame 字段 9；state：received=1 / file_done=2 / refused=3；一帧最多 4096 条
```

对端每处理一条（落库之后）回一个回执，重复收到的同样回执。作者收到 `received` → `delivered`，`refused` → `refused`；连接断了就保持原状，
下次连接重发（连接内不设重发定时器）。接收设备把一个文件完整下载并校验通过后（不论从谁那里下的）向作者发 `file_done`
（作者当时不在线就记着——`files.done_told = 0`——下次连上补发）→ `fetched`；作者自己把文件完整发给了对方时直接记 `fetched`。
只有回执者自己的投递、只有作者自己的消息会被改变。双方都发出 `backlog_done` 之前收到的 `Msgs` 按协议错误处理（关闭码 3）。
**消息只在作者与接收者之间传递**：收到的消息从不转发给第三台设备。"只收不发"会话和被拒绝的连接上不传任何消息。

收到 `Ping` 必须回 `Pong`；不认识的帧类型忽略。
关闭码：`0` 正常、`1` 不是成员、`2` 重复连接、`3` 协议错误、`4` 已被移除、`6` 刚被承认为成员，请重连。

### 10.4 文件传输

接收方每个文件开一条双向流：

```
→ XferRequest{author, seq, offset, policy, relay_ok}      // seq = 文件消息的 stamp
← XferHeader{status, size, path}
← 数据帧若干： 1 字节路径标记（1 = 直连，2 = 中转，3 = 蓝牙） + 4 字节大端长度 + 字节
← 1 字节 0（数据结束）
← XferTrailer{blake3(32), status}
```

`policy` 是接收方自己的规则（`Default=0`；`DirectOnly=1` = 接收方是 `SlowFiles::Never`；`NoRelay=2` = 接收方是 `Offline`；不认识的值按 `DirectOnly`），`relay_ok` 表示接收方用户已同意这个文件走中转。
`XferHeader.status`：`Ok=1 / NotFound=2 / SourceUnavailable=3 / BadOffset=4 / Busy=5 / WaitDirect=6 / NeedConfirm=7`；
`path` 是发送方作答时所在的路径（`Unknown=0 / Direct=1 / Relay=2`）。`WaitDirect` / `NeedConfirm` 表示发送方按中转策略不发（11.4），
此时没有数据帧；传输中途停下时，数据以 0 字节结束，`XferTrailer.status` 给出同样两个原因之一（`blake3` 为空），接收方保留已收到的部分稍后再问。
正常结束时 `XferTrailer.status = Ok`。
**提供方的检查**（每条请求流）：请求方是本机认定的在册成员；本机持有这条消息（没删）；请求方在这条消息的接收名单里；本机是作者且源文件有效，
或本机持有完整、校验过、未被改动的副本。任何一条不满足都回 `NotFound`（不区分原因，不泄露这条消息是否存在；作者的源文件变了时，前三条都满足才回
`SourceUnavailable`）。
同一连接上可并发多条流（服务方每连接最多 16 条，超出回 `Busy`）。

### 10.5 信封

只有一种信封，版本 3：`0x03 || 一次性 X25519 公钥(32) || ChaCha20-Poly1305 密文`；明文是
`Parcel { repeated SignedOp ops = 1; repeated SignedMsg msgs = 2 }`（合计 1–1024 项）。
接收方 X25519 公钥由其 Ed25519 公钥换算；密钥 = `BLAKE3-derive-key("ferrybeam envelope v3 key", 共享密钥 || 一次性公钥 || 接收方 Ed25519 公钥)`；
nonce 全零（每个信封的密钥都是新的）；附加数据 = `"ferrybeam envelope v3" || 接收方 Ed25519 公钥`。总长不超过 16 384 字节。
里面任何一项验签失败只丢弃那一项，不作废整个信封（账本操作和消息互不牵连）。版本 1、2 已删除（收到按"版本未知"拒绝）。
函数：`envelope::{seal(ops, msgs, 接收方, 上限), sealed_len, msg_fits, op_fits, open}`（`open` 只解密和解码，各项由调用方验签）。

## 11. 限制与行为细节

### 11.1 上限

文字 1 MiB；一条消息的接收者 64 台（所以"所有设备"最多 65 台的圈）；`Msgs` 帧 1024 条、8 MiB；保存的、目标还没到的撤回每个发出者 4096 条、60 天；
"已删除"记录（`gone`）长期保留（每行约 40 字节）；文件名 1024 字节（落盘时截到 200 字节并保留扩展名）；相对路径 4096 字节、目录深度 32；设备名 128 字节；
一次发送 10 000 个文件；时间线一页 500 条；并发下载 4 个；未回答的加入请求 8 个；同时处理的配对连接 16 条；
单个文件 `Tuning::max_file_size`（64 GiB）；准入链最长 128 级；每个标签最多记录 2 个截止点（各一个凭证，凭证最多 130 条操作），只为已核实日志上的标签记录；
分叉证明每台设备 1 组；握手里的凭证合计 128 KiB，每个来源 10 分钟验 20 000 条；加入时在配对连接上收 256 MiB。
等待区（接不上日志的操作：作者未知、中间有缺口、被移除作者的待核实部分）：每个作者 4096 条、合计 32 MiB（按载荷字节计）。
满了时先丢弃"最久没有新操作进来"的那个作者的全部等待操作，直到放得下（丢掉的之后同步时会再发来）；本作者已有 4096 条时新的不收。
每个来源设备 10 分钟内最多往等待区新放 16 MiB（合计上限的一半），超出则关闭与它的会话（关闭码 3）。用量由触发器维护的统计表给出，
每次检查是一次查表，不随等待区大小增长；每帧只尝试接上"下一条"，不会把整个等待区重新处理一遍。

### 11.2 来自对端的输入

- 文件名：去掉路径部分，替换控制字符和 `< > : " / \ | ? *` 以及 Unicode 方向控制符 / 斜杠形近字符，去掉首尾空格和结尾的点，
  `.` `..` 和空名变成 `file`，Windows 保留名（`CON`、`NUL`、`COM1`…、带上标数字的 `COM¹`–`COM³`、`LPT¹`–`LPT³`，含带扩展名的）加前缀 `_`。
- `rel_path`：丢弃空段、`.` 和 `..`，每一段按文件名规则清洗；只在 `export` 时用来建目录，写入前再做一次"必须在目标目录内"的检查。
  收到的文件本身落在条目自己的目录里，与 `rel_path` 无关。
- 所有帧先检查长度，并随实际到达的字节分段分配（每段 64 KiB），不按对端声明的长度预分配；操作先验签名、再看能否接上作者的日志、作者是否成员（被移除作者只认能从截止点哈希倒推核实的部分）。
- 日志（`tracing`）里只出现设备 ID 前 8 位、条目 ID、状态和错误原因；不含私钥、票据密钥、消息正文、文件内容。
  文件名和路径只会出现在返回给调用者的错误里。核心库不安装日志订阅者，由宿主程序决定输出到哪里。
  依赖库里有会刷屏的日志：设备完全没有网络时，mDNS 实现（`swarm_discovery`）每次发不出公告都记一条 WARN（每秒数条）。
  这些日志不是核心库产生的，核心库改不了它们的级别；请在宿主的日志过滤里加上 `ferrybeam_core::QUIET_LOG_DIRECTIVES`
  （目前是 `"swarm_discovery=error"`，`tracing_subscriber::EnvFilter` 语法），例如 `EnvFilter::new(format!("info,{}", QUIET_LOG_DIRECTIVES))`。

### 11.3 成员账本与消息的一致性

- 账本操作可以重复、乱序到达（直连或信箱），结果相同。**接不上作者日志末尾的账本操作在补齐之前不生效**（10.1）。
  这是为了让"作者日志的某个位置"能唯一确定它之前的全部内容（第 13 节）。**消息不受此影响**：到了就显示，不等任何别的消息，
  某个成员的日志接不上也不影响任何消息的显示。
- 消息的顺序按 `(stamp, author)`，所有当事设备看到的顺序一致。时间戳只用于排序，**不参与**成员判定。
- 成员名单是"已知的成员操作 + 已核实的日志"的纯函数（第 13 节），与到达顺序无关；`MemberAdd` / `MemberRemove` 绑定 `circle_id`，
  别的圈的成员操作不会影响本圈。日志还没同步到位时，结论可能暂时是"待定"（对别的设备按非成员处理：不收它的消息、不向它发送、
  不投它的信箱；但发给它、还没送到的投递**不取消**，保持 `waiting`，它恢复在册后照常送达），同步后与其他设备一致。
  "待定"取自成员求值本身：准入链上有一个还无法核实的截止点（`Status::Out { pending: Some(_) }`），或者只因某成员宣布了移除而本机还不知道
  这条移除（只按日志和凭证求值时它是成员）。其余不在册的设备算"确定出圈"，它名下未送到的投递取消。文件的"来源都不在了"（5.6）用同一个区分：
  作者或其他接收设备只是待定时，下载等待（`WaitingPeer`），不判为 `not_member`。
- 删除数据库但保留 `identity.key` 会导致本机序号从 1 重新开始、与其他设备手里的旧日志对不上（新操作在别的设备上永远接不上）——
  要重置请删除整个数据目录并重新配对。
- **不要拷贝或还原数据目录**（从备份恢复、在两台机器上用同一份）。还原后本机的日志比别的设备手里的短，再写就会对已用过的位置签出
  不同的操作：别的设备据此得到本机的分叉证明（`member_forked`），本机一旦被移除，它名下的准入全部作废。本机从同步对方的版本向量里
  发现这种情况时发 `log_rewound`，应提示用户删除数据目录后重新配对。还原后系统时间又倒退时，消息的 `stamp` 也可能与旧消息重复
  （重复的会被对方当成"已收到"而丢掉）。整体搬移数据目录（第 16 节）不受影响。

### 11.4 中转策略的精确行为

文件字节实际走的是**发送方选中的那条路径**，而一条连接的两端看到的路径可以不同（一端认为是直连，另一端还在中转上）。所以策略由
发送方按**自己看到的路径**执行，并且同时执行接收方的策略（接收方在请求里声明，见 10.4）；接收方另外按自己看到的路径再把一道关。
对每一块数据（256 KiB）检查一次，传输中途路径变化立即生效。

**文件经慢速线路的规则（2026-11-19 改定，本节后文与此不一致处以本段为准）**

慢速线路是中转和蓝牙；直连路径永远不受限制。规则由设置 `slow_files`（`SlowFiles`）决定，它是**接收方**的设置：

| `slow_files` | 文件在慢速线路上 |
|---|---|
| `AskAbove(n)`（默认 10 MiB） | 不超过 `n` 字节的直接传；更大的先挡住，发 `RelayConfirmNeeded`，用户 `confirm_relay(true, line)` 后才在那条线路上传 |
| `Unlimited` | 都直接传，从不询问 |
| `Never` | 文件字节只走直连。这一条对**发送**也生效：本机是 `Never` 时不在慢速线路上发文件 |

另有两条不受回答影响的限制：`RelayPolicy::Offline` 不在中转上收发任何文件字节（蓝牙照上表）；用的是共享中转（`relay` 是官方或 iroh 公共，
不是自建）且 `Tuning::shared_relay_file_cap` 不为 `None`（默认 100 MiB）时，超过这个上限的文件不走中转（两端各按自己的配置执行），蓝牙和自建中转没有上限。
这两种情况条目是 `WaitingDirect`，不询问。

大小门槛只看接收方：接收方在请求里用 `relay_ok` / `bt_ok` 告诉发送方"这个文件可以走中转 / 蓝牙"（在门槛以内，或用户同意过那条线路），
发送方在自己所在的线路上看对应的标志，不再用自己的门槛（此前双方各按固定的 20 MiB 判断）。任一方 `Never`、`Offline` 遇到中转、
超过硬上限时发送方回 `WaitDirect`。下文里的"`DirectOnly`"指 `SlowFiles::Never`，"阈值"指接收方的 `AskAbove(n)`（"大于等于阈值"现在是"大于 `n`"）。

**蓝牙也是慢速线路（2026-11-19）**：本节所有针对"中转"的规则对蓝牙路径同样适用（`ConnState::is_slow()`），包括阈值、`relay_grace`、
`DirectOnly`、`confirm_relay` 的回答。只有一处不同：`Offline` 策略下没有中转，但可以有蓝牙，这时蓝牙按 `Default` 的大小规则处理
（小于阈值直接传，否则发 `RelayConfirmNeeded`）；`Offline` 遇到中转路径的处理不变。核心库不对蓝牙设大小上限（没有服务器成本），
上限和"是否替用户回答"由应用决定（`docs/app.md`）。线上格式随之变化：`XferPath` 增加 `BLUETOOTH = 3`，数据帧路径标记增加 3，
`XferTrailer` 增加 `path`（发送方中途停下时所在的慢速线路）；`XferRequest` 增加 `bt_ok`（用户同意走蓝牙；`relay_ok` 只表示同意走中转，发送方按自己所在的线路看对应的那一个）；
`XferPolicy` 增加 `NO_RELAY = 2`（`Offline` 策略的接收方发这个值：中转上一律不发，蓝牙按 `Default`；不认识的值仍按 `DirectOnly`）。
`Offline` 策略遇到中转路径（改设置后网络重启前的短暂窗口里可能还在）一律等待，接收方和发送方都不放行。
发送方挡住文件时，接收方显示和询问的是**发送方报告的**那条慢速线路（发送方按线路检查同意，问别的线路会一直等下去）；发送方没报出慢速线路时才用自己看到的。
接收方自己的门（`wait_for_gate`）按自己看到的线路问。数据帧里不认识的路径标记按中转处理。
`conn_kind` 只把 IP 路径算作直连，既不是 IP 也不是蓝牙的路径（中转、以后新增的传输）一律算 `Relay`。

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
- 消息和成员账本的同步在 `Default` / `DirectOnly` 下都可以走中转（策略只管文件字节）。
- 这段等待不放宽任何策略：任一方是 `DirectOnly` 时，文件字节只在**发送方**选中的路径是直连时才发出，判断不做任何稳定化处理。
  上报给界面的连接状态（`peer_state` / `Member.state`）另有 3 秒的降级确认延迟，只影响显示。
- 判断依据是 iroh `Connection::paths()` 里被选中的路径；没有选中路径时按中转处理（保守）。
- 边界：`relay_ok` 和 `policy` 是接收方的声明。恶意的接收方可以谎称用户已同意，从而让 `Default` 的发送方把大文件经中转发给它
  （数据仍是端到端加密的，中转看不到内容）；发送方自己的 `DirectOnly` 不受对方声明影响。

### 11.5 连接

- 对每个成员维持一条长期的同步连接（断开后 0.5 秒起指数退避到 30 秒重拨；成员连续联系不上超过 10 分钟后上限变为 2 分钟、超过 1 小时后 5 分钟，
  省手机电量；mDNS 发现对方、推送或 `network_changed()` 时立即重拨）。
- 文件传输用按需建立的另一条连接，空闲 30 秒后关闭。
- 拨号地址来源：对方 `DeviceInfo` 里的中转地址（非 `Offline` 时）、记住的最近 8 个直连地址、mDNS（服务名 `ferrybeam`）。
  "记住的直连地址"只来自**真正走通过的路径**（连接上已建立的直连路径）；票据里的直连地址只用于那一次配对，**不再记住**（第九次会话起），
  原因见下一条。
- **经过所有已知中转拨号（第十次会话）**：中转地址部分是"对方最近在 `DeviceInfo` 里宣告的中转 + 本机配置的全部中转"（去重），
  不再只用宣告的那一个。原因：设备只在**已有连接上**宣告自己换了中转；双方都重启（或失联期间）各自换了 home relay 时，
  每一方都拨对方的旧中转，谁也找不到谁，直到某一方偶然回到对方记得的中转（真机实测：手机重启后从 usw1 换到 euc1，Mac 重启后从 euc1
  换到 aps1 / usw1，双方各拨了 5 分钟的旧中转，直到手机的 home relay 偶然切回 usw1 才连上）。iroh 会把握手同时经过给它的每个中转发出，
  对方从哪个中转收到就从哪个回。配对时（`pair`）票据带中转的话也一样：票据里的中转 + 本机配置的全部中转；票据不带中转则只拨直连地址。
- **配对时先走中转（第九次会话）**：票据既有中转地址又有直连地址时，`pair` 先只用中转拨号；`pairing_relay_head_start`（默认 5 秒）内没连上
  （或中转那一路直接失败）才同时拨直连地址，先连上的为准。总时限仍是 `dial_timeout`。用中转连上后，iroh 会自己打洞，
  直连路径真正双向可用时自动升级为直连。票据里只有一种地址时照旧直接拨。
  原因（iroh 1.4.1 / noq-proto 1.4.0 的行为）：iroh 把 QUIC 握手包同时发往它知道的对方的**所有**地址；对方的 QUIC 只在**第一个到达的握手包**
  所在的路径上应答，握手完成前从其他地址来的包一律丢弃。直连包通常先到。如果直连地址"能到达对方、但对方的回包回不来"（单向可达，
  例如公司网 → 访客 Wi-Fi），握手就卡死在这条路径上直到超时，中转明明可用也用不上。iroh 对同一设备的已知地址是所有连接共享、
  而且会保留（空闲 60 秒后才忘），所以"只走中转"只有在直连地址**交给 iroh 之前**先试才有效——这就是先中转、后直连的原因。
  代价：没有外网、但票据里有中转地址时（出票据的一方当时能上网、加入方不能），加入要多等 `pairing_relay_head_start`。
- **普通连接（同步、文件传输）没有改拨号方式**，仍是一次把中转和记住的直连地址都交给 iroh。单向可达的直连地址仍会让**这一方的**拨号
  卡到 `dial_timeout`；但成员两端都会互相拨号，反方向的拨号（它发往这边的直连包被丢弃，于是握手落在中转上）能连上，连上之后两端都选中这条中转路径，
  这一方之后的拨号也只走它。所以影响是"可能要等对方拨过来"，不会一直连不上；对方不在线（例如手机进程未运行）时本来也连不上。
  单向地址不再从票据进入"记住的地址"，所以配对引入的这类地址不会留下来。没有改成"先中转"的理由：同网无外网的设备每次新建连接都要多等，
  而且已知地址会被 iroh 保留，重试时先中转也无效。
- 本机使用的中转地址变化时自动写一条 `DeviceInfo` 操作；重启后中转没变就不写（有测试）。
  用 iroh 公共中转时，每次启动选中的"最近中转"可能不同，那时会多一条 `DeviceInfo`。
- 对端进程崩溃后立即重启、或对端换了网络：新连接到达时按 10.3 的规则立即（至多 2 秒探测）接管，不等旧连接超时。
- 监听端口（IPv4 和 IPv6 各一个）记在数据库里，重启后复用，所以别的设备记住的直连地址在重启后仍然有效；端口被占用时换新端口。
- 握手发现对端重启过（`instance` 变了）时，除替换同步会话外，还立即关闭重启前留下的传输连接。原因见第 15 节"对端重启后升回直连慢"：
  iroh 的选中路径由到同一设备的所有连接共享，残留连接会把它钉在对端的旧地址上，新连接因此没有选中路径、被本库按保守规则判为中转。

**在线状态**（2026-11-19）：唯一的依据是会话是否回应。QUIC 自己每 5 秒发保活包、30 秒没有任何包才判定连接已死（iroh 默认，未改）；
此外可以按需检查：会话上发 `Ping`，在"当前路径往返时间的 4 倍，最少 2 秒、最多 15 秒"内收到对方任何帧即算活着，否则以关闭码
`CLOSE_UNRESPONSIVE`（7）关闭连接，对方随即报 `Offline`，拨号循环照常重连。请求检查的来源只负责"请求"，不决定状态：
发出消息后 4 秒内没收到对方任何帧、`network_changed`、`Node::check_presence()`（应用回到前台时调用）。同一会话同时只有一次检查。

### 11.5a 收到的文件在 macOS 上带隔离标记（第九次会话）

macOS 上，下载完成、校验通过的文件（在 FerryBeam 内部）在改名到最终文件名**之前**被加上扩展属性 `com.apple.quarantine`，值为
`0081;<十六进制 Unix 秒>;FerryBeam;`（扩展属性跟着文件走，改名后仍在，所以最终文件名从出现起就带标记；
改名前先占位的空文件也带标记）。效果与浏览器下载相同：用户第一次打开收到的 `.pkg` / `.dmg` / 应用 / 宏文档时由系统（Gatekeeper）检查并询问。
`export` 复制出的收到的文件也打标记（本机自己发出的文件导出时不打）；带文件夹的条目（`rel_path` 里有目录）导出时，为它在目标目录里**新建**的每一层文件夹，
建好后立即打同样的标记（`xfer::create_received_dirs`）；已经存在的文件夹和目标目录本身不标。这样收到的整个文件夹（例如里面是一个 `.app` 包）
与里面的文件一样经过系统检查。
只标收到的文件、它们导出的副本和导出时新建的文件夹，发送方的源文件、数据库不标。其他平台什么也不做（iOS 另议）。
**打标失败**（例如导出目标在不支持扩展属性的文件系统上）只记一条警告日志，文件**照常落地**、条目照常 `done`——
和浏览器的做法一致：标记是给系统检查用的提示，不是下载成功的条件。
**标记值 `0081` 的含义**（标志位按十六进制）：`0x0001` = 这是下载来的文件；`0x0080` = Foundation 自己写隔离标记时也带的位
（苹果没有公开文档，这里照 Foundation 的实际写法）。两者合起来 `0x0081`。其余三段：十六进制 Unix 秒（打标时间）、
来源程序名 `FerryBeam`、事件 UUID（留空，因为不写用户的隔离事件数据库）。
标志位的选择（在 macOS 15 上用 Foundation 的 `NSURLQuarantinePropertiesKey` 读回、并让 Foundation 自己写一次对照）：
Foundation 自己写的是 0x0281（多出的 0x0200 对应它记在用户隔离事件数据库里的记录，我们不写数据库）；
0x0002 会让系统把它报告为"沙盒应用"产生的隔离（`LSQuarantineTypeSandboxed`），本应用不是沙盒应用，所以不用部分浏览器写的 `0083`；
0x0040 表示"用户已同意打开"，带上它系统就当作没有隔离，所以不设（用户第一次打开并同意后由系统加上）。

### 11.5b 收到的文件在 Windows 上带"来自网络"标记（2026-11-16，Windows 端验证）

Windows 上同一个钩子（`quarantine::mark`，调用点与 11.5a 完全相同：`finalize_part` 改名前的 `.fbpart` 和占位文件、`export` 复制出的收到的文件）
给**文件**写备用数据流 `<文件>:Zone.Identifier`，内容 `[ZoneTransfer]\r\nZoneId=3\r\n`（Internet 区域，与浏览器下载相同，不带可选的 URL）。
SmartScreen、"打开文件 - 安全警告"、Office 受保护视图据此把它当作网上下载的文件。备用数据流跟着文件走，改名后仍在。
**文件夹不标**（Windows 不检查文件夹的区域）。不支持备用数据流的卷（FAT32、exFAT）写不进去：只记警告日志，文件照常落地。
**注意**：写备用数据流会改变文件的修改时间（实测），而核心库在下载完成后记录内部文件的修改时间，之后时间对不上就认为"本机这份被改过"、不再提供给其他成员。
所以标记必须在记录时间之前写（现在的调用点满足）；**应用层不得给内部文件补写标记**。
线上格式、数据库布局、公开接口都不变。测试：`quarantine` 的 Windows 单元测试 4 个、`tests/transfer.rs` 的 `received_files_carry_the_mark_of_the_web_on_windows`。

### 11.6 续传

`.fbpart` 与最终文件同目录（`files/received/<条目>/`）同名加后缀；按相对数据目录的位置记录，数据目录整体搬家后照样续传（`tests/storage.rs`）。续传偏移取 `.fbpart` 的实际长度（不依赖数据库里的进度），已有部分会重新参与整文件哈希。
校验失败：清空重下一次，再失败则 `Failed{hash_mismatch}`。

### 11.7 磁盘空间

- 单个文件超过 `Tuning::max_file_size`（默认 64 GiB）：不下载，条目 `Failed{too_large}`。
- 开始下载（含续传、含自动下载）前：需要的字节数（文件大小减去已有的 `.fbpart`）加上余量必须不超过可用空间。
  检查的是**数据目录所在的卷**。余量 = `min(Tuning::min_free_space, 卷容量 / 10)`，即默认 1 GiB，小卷（如 8 GB 的存储卡）按 1/10。不满足时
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
use ferrybeam_core::{Event, Node, NodeConfig, Platform, SendTo};

#[tokio::main]
async fn main() -> ferrybeam_core::Result<()> {
    let node = Node::start(NodeConfig::new("./fb-data", "my-pc", Platform::Cli)).await?;
    let mut events = node.events();           // 先订阅，再读状态
    println!("我是 {}", node.device()?.id);

    // 出一张文字票据给另一台设备用；本机已有其他设备时才会收到 PairingRequest（见 5.3）
    println!("{}", node.create_pairing_ticket(TicketKind::Text).await?);
    // 用另一台设备的票据则是：node.pair("ferrybeam:pair:…").await?;

    let id = node.send_text("hello", SendTo::All)?;   // 没有其他设备时是 Err(NoRecipients)
    println!("已发送 {id}");

    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(Event::PairingRequest { request_id, name, .. }) => {
                    println!("{name} 请求加入");
                    node.respond_pairing(request_id, true)?;
                }
                Some(Event::Paired { name, .. }) => println!("已与 {name} 配对"),
                Some(Event::TimelineChanged { item: Some(id) }) => {
                    if let Some(item) = node.item(id)? { println!("{}", serde_json::to_string(&item).unwrap()); }
                }
                Some(Event::RelayConfirmNeeded { item, path, .. }) => node.confirm_relay(item, true, path)?,
                Some(other) => println!("{}", serde_json::to_string(&other).unwrap()),
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    node.wait_delivered(vec![id], Duration::from_secs(5)).await;
    node.shutdown().await;
    Ok(())
}
```

### 12.2 命令行端的建议映射

| 命令 | 调用 |
|---|---|
| `init [--name]` | `Node::is_initialized` 检查后 `Node::start`，打印 `device()` |
| `info` | `device()` + `circle().id` + `settings()` |
| `ticket` | `create_pairing_ticket(TicketKind::Text).await`（刚启动时最多等几秒中转，见 5.3），然后保持运行等 `Paired` 或 `PairingRequest`（票据只在本进程存活期间有效） |
| `pair <ticket>` | `pair()`，成功后 `wait_synced` |
| `confirm <id> [--reject]` | `pending_pairing_requests()` / `respond_pairing()`（只能在持有该节点的进程里，见下） |
| `devices` | `circle()` |
| `text <内容> [--to <设备>…]` | `send_text(内容, SendTo)` 后 `wait_delivered(几秒)` 再退出 |
| `send <路径…> [--to <设备>…]` | `send_files(路径, SendTo)`；发送方要保持在线直到各接收设备取走（投递到 `delivered`），所以要么常驻，要么等待 |
| `timeline [--with <设备> \| --to-all] [--limit] [--before]` | `timeline(Scope, …)` |
| `delete [--everywhere]` | `delete()` / `delete_everywhere()` |
| `download / cancel / confirm-relay` | 同名方法；`download` 后等 `TransferProgress{state: done}` |
| `policy <default\|offline>`、`set …`（含 `--slow-files`） | `settings()` → 改 → `set_settings()` |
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
  `create_pairing_ticket` 是 `async`：桥接层可以保持普通函数、内部 `node.block_on(node.create_pairing_ticket())`（FRB 线程池的线程不在运行时里，可以阻塞），也可以改成 `async` 后重新生成绑定；Dart 侧本来就是 `Future`，不用改。
- 本地化：`Error::code().as_str()`、`Event::Error.code`、`FileItem.error_code` 都是同一套稳定的码。
- Android：网络切换回调里调 `network_changed()`；申请组播锁后 mDNS 才能工作。收到的文件在数据目录内，保存到"下载"由应用自己写 MediaStore 后 `mark_exported`（第 16 节）。
- Android 推送：拿到 FCM 令牌时（首次启动、`onNewToken`）调 `set_push_token(Some(令牌))`；用户关闭推送或注销时调 `set_push_token(None)`。
  `onMessageReceived` 里先 `start_shared_blocking` 拿到节点，再把 `RemoteMessage.data`（字符串映射）转成 JSON 对象原样传给 `handle_push`，
  在 FCM 给的约 10 秒处理时间内 `block_on` 等它返回（或交给前台服务 / WorkManager）。`handle_push` 不需要应用先判断 `t`。
- 服务端地址写进 `NodeConfig::server_url`（首次启动的默认值）或通过 `set_settings` 改；应用自己不需要碰 `ferrybeam-api`。
- 密钥保护器由桥接层实现后放进 `NodeConfig::key_protector`。

## 13. 成员模型（规则集 Ω）

实现：`src/membership.rs`（纯函数，不碰数据库和网络）、`src/store.rs`（日志、凭证、分叉证明的接收）、`src/sync.rs` / `src/pair.rs`（传输）。
设计取舍：**安全性优先于活性**。被移除的设备绝对回不来、看不到新内容、拉不进新身份；为此接受"任何曾被合法拉入的设备都能把别人移出、
直至解散整个圈"。在成员权限平等、没有可信第三方的前提下，"被移除者事后伪造的操作"与"真实的并发操作"无法区分，只能二选一。

### 13.1 规则

术语：圈有一个**创始者**。其他设备都经由一条 `MemberAdd` 加入，这条操作的哈希是被加入设备的一个**标签**；创始者的标签由圈 ID 和
创始者 ID 派生。每条成员操作都写明作者凭自己的哪个标签行事（`auth`）。每个作者的日志是一条哈希链（10.1）。

1. **有根**。标签"有根"，当且仅当存在一条从创始者到它的 `MemberAdd` 链：每一条签名有效、属于本圈、由上一条所加入的设备凭上一条的
   标签签发，链长不超过 128。这个判定不看任何移除、截止点和日志位置。
2. **移除**。`MemberRemove` 有效，当且仅当签发者凭一个属于自己的有根标签行事。有效的移除**永久有效**。它写明一台设备、该设备的
   **一个**标签和**截止点** `(seq, hash)`（目标日志上的一个位置）。主动退出是移除自己，截止点就是这条操作本身。
3. **标签的状态**。没有有效移除：**在册**。只知道一个截止点：**截止**于该点。知道两个不同的截止点，或截止点在位置 0，或者已知
   目标设备在截止点及之前的某个位置签过两条不同的操作（分叉证明）：**作废**，等同于截止在一切之前。作废之后不再接受该标签的任何截止点。
4. **成员**。设备是成员，当且仅当它有一个在册的标签，并且沿准入链向上每一条 `MemberAdd` 都算数：签发它所凭的标签在册；
   或者该标签截止于 `(s, h)`，而这条 `MemberAdd` 的位置不超过 `s`，并且位于以 `h` 结尾的那条哈希链上。
5. **内容**（账本里的成员操作和设备信息；消息不在账本里，规则见 10.1a）。成员写的操作全部接收。非成员：如果它有一个准入链成立、状态为"截止"的标签，接收到截止点为止、且只接收
   以截止点哈希结尾的那条链上的操作；否则不再接收它的任何操作。已经持有的内容从不删除。

规则之间的依赖是单向的，没有"一个操作使某条移除失效"的规则，所以没有环。

### 13.2 三条原则（第三轮审查后）

前两轮的问题几乎都出在"不随作者日志走的成员操作"上。现在这一层只剩一种东西：

1. **准入只在签发者的已核实日志上算数。** 求值只看本机已经提交到哈希链上的 `MemberAdd`。单独出现的准入（握手里出示的、成批送来的、
   位置超出日志的）不使任何人成为成员，不保留，也不影响任何别的判断。没有"担保"、没有"散落的准入"、没有为核实不了的准入保留的状态。
   规则 1 的"有根"只用于判定**移除**是否有效（见原则二），它比"在日志上"弱，是有意的。
2. **唯一脱离日志存在的成员操作是移除，以自包含的凭证为单位**（13.3）。凭证整体验证、整体保存、整体转发，从不拆开，不受任何全局
   条数上限截断。
3. **（已取消）内容与成员状态绑定。** 原来每条操作带 `learned`（作者已得知被移除的标签），接收方知道这些移除之前不应用。
   消息搬出账本后它只保护很少的元数据（设备名、成员操作），却带来到达顺序相关和卡住的问题，已去掉（`docs/p2p-design.md` 18.2）。
   "已得知移除的设备之后写的内容不流到被移除的设备"改由消息规则给出：作者只发给自己认定的在册成员、文件只提供给接收名单里的在册成员、
   消息从不转发（`docs/p2p-design.md` 3、7、9、14.1）。账本操作本身不再受此约束，见 13.7 第 4 条。

### 13.3 凭证

**凭证** = 一条 `MemberRemove`，前面带着证明其签发者"有根"所需的**全部** `MemberAdd`（从创始者那一端排起，最多 128 条）。
只验签名和 `auth` 的衔接（规则 1）。线上是一个 `OpBatch`，移除在最后。**凭证必须自包含**：接收方验证时可以用自己日志上持有的准入补齐，
但保存时把验证用到的整条链（不论来自凭证还是来自本机日志）一并写进去，转发时原样发出；发送方不得省略任何一环（第四轮审查第 1 项：
只保存凭证里带来的那部分，会让本机转发出别人验证不了的凭证，各设备名单从此不同）。

- 记录：每个标签最多记录**两个**不同的截止点（规则 3：两个即作废），各保留一个凭证；之后针对该标签的凭证一律忽略——不保存、
  不改变任何状态、不触发重发。移除和签发者的整条准入链都在本机已核实的日志上时，不另存凭证，转发时从日志现取。
- **只为准入在本机已核实日志上的标签（含创始者标签）记录**。其余的凭证直接丢弃——下次会话对方还会再发，而标签进了日志的那一刻
  它就会被收下。因此保留量有界：≤ 日志上的标签数 × 2 个凭证，每个最多 130 条操作。
- 凭证点名的设备必须是该标签所属的设备，否则无效。
- **分叉证明** = 同一作者、同一位置、两条不同的已签名操作。每台设备保留位置最低的一组，和凭证走同样的通道。

### 13.4 每个入口走同一套判定

所有入口最终只调用两个函数：`Store::ingest`（日志操作）和 `Store::ingest_groups`（凭证与分叉证明）。

- **同步**：凭证帧 → 日志 → 凭证帧（10.3）。日志操作只按 10.1 的接收规则进入各自作者的日志；凭证帧只按 13.3 处理，
  不进日志也不进等待区。
- **握手**：`Hello.removals` 是凭证，按 13.3 摄入；`Hello.proof`（准入）本身不被摄入，只用来决定是否"只收不发"地向对方要签发者的日志。
- **拒绝帧**：`proofs` 是凭证和分叉证明，按 13.3 摄入；没有任何"只验签名就认定自己被移除"的捷径。
- **配对**：应答只给圈 ID 和创始者；随后的日志和凭证与同步完全相同。加入方从创始者的日志开始逐层求值。
- **信箱**：信封里是日志操作，走 `ingest`；其中的移除若接不上作者日志，而同一信封带着使其签发者有根的准入，则按凭证处理。
  接不上作者日志的操作留在等待区，直到某次同步补齐。（"投递时把对方可能缺的凭证一并带上"这项优化**没有做**。）
  例外：离开结束时，移除自己的操作直接投进各旧成员的信箱一次。
- **重启重建 / 换圈**：成员索引只从已核实的日志重建（`reindex_committed`），与逐条提交时走同一个函数；凭证表、分叉证明留在库里。
- **已出圈作者的日志**：只按规则 5 接收。收到的操作先放进等待区；每批操作处理完后，若截止点以内每个位置都有等待的操作，才从截止点哈希
  倒推一次（上一次倒推没成功、而该作者的等待区此后没有变化时不再倒推），整条链接上本机已持有的末尾才提交。倒推中发现哈希对应的操作不在它该在的位置，或整条链接不上本机的日志，
  就把该截止点记为"不可达"（此后按"对不上"处理，不再是"待定"），手头有两条同位置操作时记下分叉证明。**从不替换或删除已持有的操作。**

### 13.5 离开中

设备主动退出，或者得知自己已不在圈里（被移除，或准入链上某一环被截掉），都不立即换圈，而是进入**离开中**：它留在原来的圈里继续
连接各成员，每次握手出示（a）它移除自己的那条操作，（b）一切说明它为何出圈的凭证——这些可能只有它一台设备持有。
直到有一名在它看来在册的成员拒绝它（`Reject{NotMember}`），**并且拒绝帧里出现了本机持有的、说明本机为何出圈的某条移除**（证明对方确实
记下了），它才另起单人新圈。没有这样的移除的拒绝（例如来自同样已被移除、或尚未得知的设备）不结束离开。
得知自己出圈的那一刻（同一个数据库事务里）就进入离开中，所以界面和 `circle()` 不会看到"本机还在旧圈、名单里却没有自己"的中间状态。
离开以任何方式结束（成员确认、加入别的圈）时，说明本机为何出圈的凭证连同自我移除按旧圈保存，之后旧圈成员连上来时随
`CircleMismatch` 拒绝帧出示，离开结束时也经信箱直接投给旧圈成员各一次——所以即使离开结束时没有成员得知，之后连上来的成员也能得知（审查 B1（a））。
"仍在离开中才换圈"的检查与换圈在同一个事务里。
被移出的情形下，`removed_from_circle` 事件在换圈完成时发出；3 秒内没有成员确认也会发出，那时 `circle().leaving` 仍为 `true`。

另外，若它是被一个**与自己日志对不上的截止点**移除的（位置超过自己日志的末尾，或该位置的哈希不是自己的），别的设备无法区分"伪造"和
"还没同步到"，它拉进来的设备会一直停在"待定"。这台设备自己知道：它签一条移除自己该标签的操作，使该标签有了第二个截止点而作废，
其下的设备于是被明确地判为出圈并得到通知。

### 13.6 保证

攻击者持有**已被移除（或已退出）设备**的私钥，可以签任意操作、分叉该设备的日志、凭它铸造任意多的新身份。对每一台已得知该移除的诚实设备：

- 该设备的标签不再在册，没有任何操作能使它恢复；它在截止点之后签的准入、以及铸造出的身份签的准入，不使任何设备成为成员。
  （同一个设备 ID 可以经一次**新的配对**重新成为成员：由一名在册成员签发新的准入、得到新的标签，旧标签和它截止点之后的内容照旧作废。
  这是规则允许的一次新配对，不属于"回来"。）
- 它在截止点之后签的内容不被接收，也不被转发。
- 没有任何操作会使诚实设备删除已持有的内容；被移出时进行中的下载只是停下，`.fbpart` 保留。
- 持有相同日志、相同凭证和相同分叉证明的诚实设备算出相同的成员名单；到达顺序、成组与否不影响结果。
  测试：3000 组随机调度（整次会话、只送日志、信箱式的零散操作、只送凭证、攻击材料随机投给任一设备、连接尝试）之后互相同步，
  检查仍在圈内的设备名单一致、伪造身份不是成员、被移出的设备都已得知。
- 保留量有界（13.3）；单次摄入的代价不随攻击者累计输入增长（测试：3000 个伪造凭证 + 1000 条散落准入分 100 批，每批耗时持平，
  结束后成员索引、截止点表、等待区都与灌入前相同）。
- 移除总能签发；有多个标签的设备被完整移除；被移出的设备连接任一记下了移除的成员时，拿到能自行验证的完整凭证
  （以及使其准入链断开的分叉证明）。端到端测试 `tests/membership.rs`：经第三台设备转发的凭证可验证、被移出的设备从拒绝帧得知并走完离开、
  主动退出（有成员在线 / 无成员在线、重启后继续 / 先连上一个只回空拒绝的设备）、加入中途重启。
- 离开结束后，说明仍保留并出示给连上来的旧圈成员（13.5），所以"被移除的设备借离开把成员挤出圈而无人得知"不成立：
  只要被挤出的设备之后与任一旧成员连上，该成员就得知。

### 13.7 不保证（界面和使用说明需要知道）

1. **任何曾被合法拉入的设备（私钥泄露、客户端被改造）都可以移除圈里任何设备，直至把整个圈解散**；被移除的设备也一样。
   它还可以为任何已被移除的标签补一个不同的截止点，使该标签名下的准入全部作废。受影响的设备收到 `removed_from_circle`，
   内容都在，需要重新配对。它做不到的是：让自己或自己铸造的身份回到圈里、读到此后的内容。
2. **截止点早于某些准入时，被那些准入拉进来的设备要重新配对。** 诚实成员取本机已核实的末尾为截止点（并先等一等同步，5.2），
   但本机落后时仍可能截掉后来者；两个成员几乎同时移除同一台设备、或设备退出的同时被别人移除，会出现两个不同的截止点而作废。
3. **被恶意截断的设备的历史不再传给之后加入的设备**：截止点之后（或标签被作废后全部）的内容留在已经持有它的设备上，不再转发。
4. **尚未得知移除的设备**在得知之前仍把被移除设备当成员，接受它签的操作和发来的消息，包括它拉进来的身份，并把自己的账本同步给它、
   把消息发给它、给它提供名单里有它的文件；得知之后纠正（未送到的投递取消）。已得知者之后写的账本操作（设备名、成员操作）也会经尚未得知的设备传给被移除的设备
   （原则三已取消），包括新设备的准入标签、名字和中转地址——被移除的设备可以借标签作废那台新设备，但这种破坏能力不超出第 1 条（它本来就能作废创始者、解散整个圈）；消息不会，因为消息只发给作者认定的在册成员、从不转发。新配对的设备从发起方收到全部凭证，没有这个窗口。
5. **仍在册的设备被攻破**不在防护之内：它可以移除任何人、拉任何设备进来；它给不同成员看不同的日志时，各成员的名单会不一致，
   直到有人发现（`member_forked` 事件）并移除它——移除之后它名下的准入全部作废。它被移除**之前**在日志上拉进来的设备仍是成员，需逐个移除。
6. **加入方信任发起方给出的圈 ID 和创始者**，其余自己核实。
6a. **被移除过的设备重新配对时没有额外的询问**（机主 2026-11-19 决定不做）：它和任何新设备一样，经二维码配对无需任何人确认，
   经文字码也只在出码方已有设备组时确认。只有自己的设备显示码时，可以被持码者不经确认地拉进别人的组（5.3 的"设计后果"）。
7. 一个无法核实的截止点（位置超过任何人持有的日志）之下的设备停在"待定"：别人把它们当非成员，它们自己继续运行并收到
   `not_recognized` 事件。被截的那台设备在线时会按 13.5 把它了结；它不在线（或不诚实）时一直如此，需要用户退出后重新配对。
8. 离开中的设备若始终联系不上任何成员，就一直停在离开中（`circle().leaving`）；它的移除也在信箱里，但本机不以信箱为准结束离开。
9. 凭证只能从持有它的设备那里经同步拿到，信箱不带（离开结束时的那一份除外）。
10. 准入链超过 128 级后不能再从链尾的设备发起配对。
11. 握手里凭证的验签限额按来源设备 ID 计（每 10 分钟 20 000 条）。任何人都能换新密钥连进来，所以这只限制单个身份；
    每条连接的验签量仍受握手帧上限（320 KiB）约束。
12. 从旧备份恢复数据目录：本机发现时发 `log_rewound`，此后照常运行，不会自动修复；检测之前（以及用户处理之前）写下的操作
    在已持有旧日志的设备上接不上或形成分叉证明（`member_forked`）。处理办法是删除数据目录后重新配对。
13. 被移除的设备在离开结束时若没有任何成员得知，且之后再也不与任何旧成员连接、也没有服务端信箱，旧成员不会得知（B1（b）未实现，见第 15 节）。

### 13.8 与主管给出的文本的出入，及理由

- **"多条移除取最小截止点" 改为 "两个不同的截止点即作废"**（第二轮）。反例：手机 M 失窃，A 以 (3, h3) 移除它；盗贼用 M 的私钥在位置 2
  另签一条准入（M 日志的分叉），再以任一有根身份签一条移除 M、截止点取在分叉上的操作。取最小 ⇒ 截止点落到伪造的链上。
  "必须同时落在所有截止点之内"才安全；"不同即作废"是它不需要链数据、每个标签只需两条记录的保守近似。
- **"哈希对不上的移除整条忽略" 改为 "移除永远成立，哈希只决定截止点之内什么算数"**（第二轮）：否则被移除方可以靠分叉让移除在部分设备上被忽略。
- **原则一里"配对完成前把各签发者日志前缀同步给加入方"**：实现为配对连接上直接发送全部日志（与同步补发同一格式），而不是只发前缀——
  日志本来就要全部同步，且"哪些前缀够用"取决于求值结果。
- **原则二"拒绝帧附上截止位置上的那条操作"**：实现为"对方出示的准入所在位置上本机持有的另一条操作"，它与对方的准入合起来正是分叉证明；
  单独一条截止位置上的操作不能证明对方的准入不在链上。
- **原则三**：原来用增量列出标签（`learned`）表示；2026-11-18 整条原则取消（13.2）。
- **`NotSynced`**：主管要求"超时后照样签发"。散落准入去掉之后，本机不再有"已知但没同步到的准入"这一信号，改为看已连接成员报告的日志长度，
  等最多 5 秒；错误码已删除。
- **新增"离开中"与对截止点的自我了结（13.5）**、**分叉证明**、**准入链上限 128**：见各小节。

## 14. 与规格的偏离

| 规格 | 实际 | 原因 |
|---|---|---|
| §3.2 一台设备只属于一个圈，加入时放弃原来的单人圈 | 已有设备组的设备从不搬家：它用别人的码时，对方（只有自己的话）加入它；两台都有设备组则 `both_in_circles`，需先让其中一台 `leave_circle()` 或被移除（2026-11-19 起；之前是 `join` 返回 `already_in_circle`） | 避免误扫票据就丢掉现有的圈 |
| §4.1 操作 | 每条操作带 `prev`（作者上一条操作的哈希）；签名域改为 `ferrybeam/op/2` | 作者日志成为哈希链，移除的截止点才能钉住被移除设备的全部过去（第 13 节） |
| §4.1 `MemberAdd { device }`、`MemberRemove { device }` | 两者都带 `circle_id` 和 `auth`；`MemberAdd` 带名字和平台；`MemberRemove` 带被撤销的标签和截止点 `(seq, hash)` | 安全审查：按时间戳折叠的成员名单可以被已移除的设备倒填操作改写。现在的判定不使用时间戳，规则见第 13 节（两轮审查后定为规则集 Ω） |
| §4.1 `File` | 带内容的 BLAKE3 哈希；`send_files` 因此要先把文件读一遍 | 安全审查：从非作者的成员处下载时，内容此前没有任何签名可核对 |
| §4.2 版本向量 | 版本向量是"已核实日志的长度"；接不上日志末尾的操作先等待、**不生效** | 哈希链要求按顺序核实。代价：信箱里先到的后一条要等前一条到了才显示（11.3） |
| §4.2 同步消息 | 增加了 `Have`（确认 / 请求重发）、`Reject`（带一组说明原因的操作）；`Hello` 带自己的准入和自己签过的移除；补发末尾另发一帧"尾部"（10.3、13.3） | 让发送方知道对方确实收到；让被移除的设备得知自己被移除；让不属于任何可同步日志、却决定成员名单的移除到达所有设备 |
| §3 / §4 移除 | 移除和退出都不删除任何设备上的内容 | "被移除就清历史"可被伪造的移除利用；现在最坏结果只是成员关系变化 |
| §5 来源选择 | 作者返回"来源不可用"时，本轮若没有其他成员能提供，条目标记 `SourceUnavailable` 并停止自动重试 | 规格未说明；之后可手动 `download()` 再试 |
| §5 / §6 中转确认 | 询问只出现在接收方界面；发送方按自己看到的路径和双方策略决定发不发，需要同意时回 `NeedConfirm`，由接收方询问用户 | 接收方才有对应的时间线条目和界面；但文件字节走的是发送方选中的路径，所以由发送方把关（安全审查） |
| §5 传输格式 | 文件字节分帧，每帧带发送方所在路径；结尾带状态 | 接收方显示的"直连 / 中转"取自字节实际走的路径；发送方可以中途按策略停下 |
| §6 `DirectOnly` | 任一方是 `DirectOnly`，发送方就只在自己的路径是直连时发 | 更严格，符合"文件字节必须等路径变为 Direct 才发送" |
| §8 接口列表 | 新增：`start_shared`、`start_shared_blocking`、`block_on`、`is_initialized`、`item`、`leave_circle`、`pending_pairing_requests`、`network_changed`、`wait_synced`、`ingest_envelope`；事件新增 `CircleChanged`、`Lagged`、`SendPreparing`；`TransferProgress` 增加 `state` 和 `path` | 应用负责人真机验证后的要求，以及命令行端的需要 |
| §8 `set_push_token` / `handle_push` | 没有配置服务端时返回 `unsupported`（令牌仍会保存） | 与第一阶段行为保持一致，界面可据此提示"未配置服务端" |
| §4.3 一个信封一个操作 | 只有版本 3 信封，装账本操作和消息（见 10.5） | 服务端文档建议合并小操作以减少请求和限速压力；点对点消息 |
| §4 / §5 整个圈共用一条时间线 | 点对点消息：每条消息写明接收名单，只在作者与接收设备之间传递；账本只记成员变更和设备信息 | 老板 2026-11-18 确认，见 `docs/p2p-design.md` |
| §4.3 投递 | 只投递本机自己写的操作（从信箱或直连收到的别人的操作不再转投） | 作者自己负责投递；避免把操作投回作者或重复投递 |
| §7 / §8 新增接口 | `server_status()`、`ServerStatus`；错误码 `mailbox_full`、`mailbox_forbidden`；`Tuning` 新增 6 个服务端相关字段 | 界面需要知道投递失败和待投递数量 |
| §2 Protobuf | 用 prost 派生宏手写消息，没有 `.proto` 文件 | 构建不依赖 `protoc`，Android 交叉编译更简单 |
| §6 地址发现 | 不使用 n0 的 DNS / pkarr 发布（只用 `presets::Minimal`） | 规格要求"不依赖第三方地址查询服务" |

## 15. 状态

**配对不分方向、两类票据、确认规则（2026-11-19）——不兼容改动：配对的线上格式变了（ALPN `ferrybeam/pair/4`）；数据库布局不变；成员模型（第 13 节）不变**

- 公开接口：`Node::join` 删除，改为 `Node::pair(ticket)`（谁加入谁由两台设备决定，5.3）；`Node::create_pairing_ticket(kind: TicketKind)`
  （`TicketKind::{Qr, Text}`，各有有效期）；新增 `Node::void_pairing_tickets()`；新增事件 `Event::Paired { device, name }`；
  `Error` / `ErrorCode` 删除 `AlreadyInCircle`（`already_in_circle`），新增 `BothInCircles`（`both_in_circles`）、`AlreadyPaired`（`already_paired`）、
  `PairingBusy`（`pairing_busy`）；`Tuning` 新增 `qr_ticket_ttl`（60 秒）。桥接层要重新生成绑定。
- 线上格式：`PairRequest` 新增字段 4 `invite`、5 `grouped`；`PairStatus` 新增 6–9；票据格式不变（10.2）。
- 行为：只有"文字票据 + 出码方已有设备组"才发 `PairingRequest`，其余由核心库自己接纳；票据是否过期由出票据的设备判断；
  出码方暂时忙（`Busy`）时票据不被用掉。
- 审查后的修正（同日）：只有 `Busy` 放回票据，`BothInCircles` / `SameCircle` 用掉票据并发 `Event::TicketSpent { kind }`（新增）；
  配对里的开流、写帧、发送日志都有时限（10.2）；应用在离开前台时也作废票据。
- 测试：`tests/pair_direction.rs`（14 个：五种状态组合、离开中的设备、互扫、确认规则的每一格、两类票据的有效期 / 名额 / 页面关闭作废、
  反向流程里对端不回应时 10 秒放手；另有
  反向流程拒绝错误密钥 / 用过的票据 / 邀请被别的设备或别的连接出示）；`pair.rs` 单元测试（票据表、`plan`、`needs_confirmation` 的全表）；
  `ticket.rs`（密钥在文本末尾 48 个字符内）；`tests/ble.rs` 增加反向流程走纯蓝牙。原有测试里需要"主机询问用户"的，改为先给主机配一台设备。

**去掉 `learned`（2026-11-18，`docs/p2p-design.md` 18.2）——不兼容改动：线上格式和数据库布局都变了（布局 4、ALPN `/3`），删数据目录后重新配对**

- 线上格式：`OpPayload.learned`（字段 5）删除，字段号保留不用；本机不再写只带 `learned` 的空操作。三个 ALPN 改为 `/3`。
  `SyncHave.resync` 保留，但不再因"操作在等移除"而发出。
- 数据库布局 4：删除 `told`、`noted` 表。
- 行为：接上作者日志末尾的操作立即生效，不再等它点名的移除；不再有"被宣布的标签暂扣"、每作者 1024 条的上限、向对方要凭证的重发退避。
  13.2 原则三取消，13.3、13.6、13.7 相应修改。
- 公开接口：删除 `ErrorCode::SyncStalled` / `Error::SyncStalled`（`sync_stalled` 不再出现）；`Op::create_with` 删除（只剩 `Op::create`）；
  `store::Outcome.gated`、`Store::stalled_author` 删除。`Node` 的方法签名不变，桥接层不需要重新生成。

**安全审查修复（2026-11-18，`docs/p2p-design.md` 第 18 节）——数据库布局 3（不写迁移，删数据目录），线上格式不变（ALPN 仍是 `/2`）**

- 公开接口：`delete_everywhere` 返回 `Result<Option<ItemId>>`（撤回的编号）；`wait_delivered` 可等它。`store::Verdict` 新增 `Later`（不回应）。
- 数据库：`noted` 主键改为 `(标签, 宣布者)`；新增 `farewells`（离开结束后按旧圈保存的说明，最多 16 个）。
- 上限：单条账本操作 16 KiB（`MAX_OP_BYTES`）；单个凭证（链 + 移除）合计 256 KiB，超出的不收。
- 消息：已知种类字段超限的消息签名校验失败；不认识的种类确认但不保存；暂时性原因不回应；确定出圈者的未送到投递和保存的撤回丢弃
  （待定者的保留）；"来自未来"的撤回不保存；对话列表只列见过名字的设备；删除时停下正在进行的上传；向对端发消息前逐帧复查
  对端仍在册且投递仍未完成。

**点对点消息（2026-11-18，`docs/p2p-design.md` 第 16 节步骤 1）——不兼容改动：线上格式、数据库布局、公开接口都变了，删数据目录后重新配对**

- 成员账本：`OpBody` 只剩 `MemberAdd`、`MemberRemove`、`DeviceInfo`（字段号 10–12 保留不用，`OpKind` 1–3 退役）；规则集 Ω、凭证、分叉证明、
  离开中、握手 / 拒绝帧不变。`join` 失败回滚不再为"已下载了文件的作者"保留日志。
- 消息（10.1a）：新增 `MsgPayload` / `SignedMsg`（签名域 `ferrybeam/msg/1\0`）、`Parcel`、同步帧 `Msgs`（8）/ `MsgAcks`（9）。
  `ItemId.seq` 现在是消息的 `stamp`。接收规则 10.1a；投递、回执、`file_done`（10.3）；撤回与"已删除"记录（5.5）。
- ALPN 全部改为 `/2`；信封只有版本 3（`Parcel`）；`XferRequest.seq` = 消息的 `stamp`，提供方检查请求方在接收名单里（10.4）；
  下载来源只有作者和其他接收设备（5.6）。
- 数据库布局 2：删除 `items`、`tombstones`、`handed`；新增 `msgs`、`msg_rcpt`、`deliveries`、`gone`、`retracts`（先到的撤回）、`names`（见过的设备名，
  由 `devinfo` 上的触发器维护）；`files` 新增 `done_told`，主键含义改为 `(作者, stamp)`；`outbox` 只排账本操作（消息的待发信箱队列由
  `deliveries.state = waiting` 得出）。
- 公开接口：`send_text` / `send_files` / `send_files_moving` 多一个 `to: SendTo`；删除 `send_files_to`、`send_files_moving_to`、`FileItem.recipients`；
  `timeline` 多一个 `scope: Scope`；新增 `conversations()`、`delete_everywhere()`、`wait_delivered()`；`delete` 改为只删本机；
  `TimelineItem` 新增 `to_all`、`recipients`、`deliveries`；新类型 `SendTo`、`Scope`、`Recipient`、`Delivery`、`DeliveryState`、`Conversation`
  （`Recipient` / `Conversation` 带 `platform: Option<Platform>`）；`item()` 签名不变；"来源都不在了"时文件条目变为 `SourceUnavailable` / `not_member`；
  新错误码 `no_recipients`；`Tuning::delivery_ttl`（30 天）；`mailbox_full` / `mailbox_forbidden` / `too_large` 事件带 `device`；
  `timeline_changed` 也在投递状态变化时发；`CleanupReport.kept_for_peers` 按投递状态判断。测试钩子：`debug_message`、`debug_messages`、
  `debug_receive_msgs`、`debug_request_file`、`debug_msg_count`、`debug_saved_retracts`。
- 2026-11-18 裁决：成员暂时"待定"时不取消发给它的投递，保持 `waiting`，恢复在册后照常送达（11.3）；确定出圈才取消。
- 自行决定的细节（报告里逐条列出）：开始离开设备圈时就取消未送到的投递；`delete` 时本机发出的消息的投递记录随消息一起删除（等同取消）；
  `outbox` 表保留给账本操作；`SendTo::Devices` 超过 64 台报 `too_large`、名单里有非成员报 `not_member`。
- 未做：命令行端、应用桥接层跟进（编译不过，由各自负责人改）；独立安全审查（`docs/p2p-design.md` 14.3）。

**中转固定选择、官方地址进核心库（2026-11-17）——公开接口有变化；数据库设置项取值变化；线上格式不变**

- `RelayChoice::Default` 改为 `Official`，表示官方中转，且就是"没有选过"：不写入数据库（设置项 `relay` 不存在）。
  不再有"自动"，也不再探测或回落：选了哪个就用哪个。
- 官方地址成为核心库常量 `OFFICIAL_RELAY` / `OFFICIAL_SERVER`。删除 `NodeConfig::server_url` 和 `NodeConfig::default_relays`，
  新增 `NodeConfig::official_services`（默认 true；测试与开发设 false）。`TestOptions` 新增 `server_url`。
- `Settings.server_url` 为 `None` 表示官方服务端（以前表示不用服务端），未设置时不存。
- 新增 `Node::relay_connected()`；`ServerStatus` 新增 `url`。
- 没有兼容旧取值：数据库里旧的 `relay = default` 会被当作自建中转地址"default"而无法使用，删数据目录即可。

**发布前不做向后兼容（2026-11-17）——数据库布局重置为 1；公开接口有变化；线上格式不变**

- 删除数据库升级代码（布局 4 → 5 的升级与它的测试）和"打开时重算等待区统计"（统计由触发器维护）；后加的表并入建表语句。
  布局重新编号为 1：现在的布局就是第 1 版，任何其他布局启动时返回 `storage`，提示删除数据目录。
- 设置：`Settings.relay_url: Option<String>` 改为 `Settings.relay: RelayChoice`（`Default` / `IrohPublic` / `Custom(url)`），
  "没有选过（自动）"和"明确选 iroh 公共中转"分开存，空值不再表示 iroh 公共中转。数据库设置项 `relay_url` 改为 `relay`。
  中转的选择逻辑不变（`Default` 即原来的"没有设地址"）。
- 命令行端本机通道：握手必须先于请求，不带握手的连接得到 `unauthorized`。

**第四轮审查后的修复（第十二次会话）——不兼容改动：数据库布局变化（删除数据目录后重新配对）；线上格式有增补；公开接口有变化**

做了什么（对应审查意见编号）：

1. 【高】凭证自包含：`accept_cut` 用"凭证带来的 + 本机日志上的"准入补齐签发者的整条准入链来验证，保存时把整条链写进凭证；
   只有移除和整条链都在本机已核实日志上时才不另存。`build_unit` 不再临时拼接，原样发出保存的凭证（13.3）。
2. 【中高】等待凭证的退避：每次会话只发一次 `resync`，之后只在对方的凭证帧改变了本机状态或 10 分钟后再发；请求过仍在等时发 `sync_stalled`。
3. 【中】拒绝帧遇到分叉不再提前返回：先放分叉证明，再放凭证。
4. 【中】`learned` 点名、本机日志上没有的标签不再换来凭证，只记（标签, 作者），每个作者累计 1024 条；之后那个标签的准入若进来而移除未知，
   在宣布者在册期间按已移除对待。本机自己的操作只宣布本机持有凭证的标签。
5. 【中】离开中只在拒绝帧里出现本机持有的、说明本机出圈的移除时才结束；结束时把退出操作直投各旧成员信箱一次；`join` 在发起方接受后才结束离开。
   得知出圈的那一刻（同一事务）就进入离开中。
6. 【低中】加入中重启：启动时继续等 `join_sync_timeout`（新增 `Tuning` 项，默认 30 秒），仍不成则放弃，删掉这次加入收下的别人的日志
   （已下载过文件的作者整条保留，`files/` 下不删任何文件），回到单人圈。
7. 【低】已出圈作者的等待区：倒推失败后，该作者等待区不变就不再倒推（`walked` 表）；握手里的凭证不再只取前 64 组（离开中的设备把自己的说明排最前）；
   "只收不发"会话只回圈 ID 和签发者日志长度、只收签发者的日志；配对连接上收的数据上限 256 MiB；握手凭证验签每个来源 10 分钟 20 000 条；
   对方持有的本机日志比本机长时发 `log_rewound`（从旧备份恢复的检测，只检测不修复，说明见 11.3）。
8. `Event::Error` 新增 `device: Option<DeviceId>`，`member_forked` / `not_recognized` / `sync_stalled` 时给出完整设备 ID。
9. 端到端测试 `tests/membership.rs` 7 个（见 13.6 的列表；"先连上已被移除的设备"用一个对每次连接都回空拒绝帧的假节点模拟）。
10. 布局不一致的数据库启动时拒绝并提示删除数据目录。

另：离线成员的重拨上限随离线时长放宽（10 分钟后 4 倍、1 小时后 10 倍，推送 / mDNS / `network_changed()` 仍立即重拨）；
`tests/storage.rs` 一个竞态（条目到达接收方之前就调 `download`）改为先等条目到达。

线上格式：`Hello` 的结构不变，但"只收不发"时回的 `Hello` 只含两项；凭证内容变为总是带整条准入链（不再带被移除标签自己的 `MemberAdd`）。
数据库：新增 `noted`、`walked` 表，`meta` 新增 `join_base`。公开接口：`Event::Error.device`；`ErrorCode::SyncStalled` / `LogRewound`
（`sync_stalled` / `log_rewound`）；`Tuning::join_sync_timeout`。**穷尽匹配 `Event::Error` 的调用方要加 `device` 或 `..`**：
命令行端 `crates/ferrybeam-cli/src/daemon.rs:262`、桥接层 `app/rust/src/api/node.rs:461`。

测试（Windows，接手的工程师复跑）：接手时 `cargo test -p ferrybeam-core` 有 2 个单元测试失败（`n1_cutting_a_bystander_does_not_keep_the_attacker_in`、
`a_device_cut_beyond_its_log_settles_it`），原因是"得知出圈即进入离开中"之后测试辅助函数 `is_in` 的含义变了，已改测试辅助函数（离开中不算"在圈里"）。
之后核心库全部测试通过（单元 125、集成 12 个文件，`membership` 7 个）；clippy 0 警告、fmt 通过、`cargo ndk -t arm64-v8a check` 通过。
`pairing_sync` 的 `mutual_removal_is_exchanged_in_the_handshake_and_takes_both_out` 单独连跑 10 次、全量 2 次都通过，没有复现；
从代码上推了几条可能的到达顺序都能收敛，根因未查明（倾向于负载下的拨号超时：这个场景里只有 alpha 会主动拨号，别人都不把它当成员）。

未验证：命令行冒烟（命令行端编译不过，等跟进）；应用桥接层（同上）；`deliver_farewell` 的信箱直投没有自动化测试；重拨间隔放宽只有单元测试；
握手验签的限额按设备 ID 计，换新密钥可绕过（每条连接仍受 320 KiB 帧上限约束）。修完后需要两位审查者再次独立复验。

更新时间：收到的文件存应用内部（第十一次会话）。以下各小节按时间倒序，较早的小节里的测试数量和规则描述是当时的；
**成员模型以第 13 节为准，第六、第七次会话小节里描述的机制（担保、散落准入、尾部、`not_synced`）已被取代。**

**收到的文件存应用内部（第十一次会话）——线上格式不变；数据库布局变化；公开接口有变化（第 16 节）**

- 收到的文件、`.fbpart`、手机交给核心库保管的待发送文件都在 `<data_dir>/files/`，数据库按相对数据目录的位置记录。设计见 `docs/design.md` 第 14 节。
- 公开接口：删除 `Settings.download_dir`、`NodeConfig::default_download_dir`；新增 `send_files_moving`、`export`、`mark_exported`、`delete_stored`、
  `cleanup`、`storage_usage`，类型 `CleanupRule` / `CleanupReport` / `StorageUsage`，`FileItem` 三个字段，事件 `storage_warning`（**穷尽匹配 `Event` 的调用方要加分支**），
  `Tuning` 三项。行为变化：`send_files` 拒绝数据目录内 `files/` 以外的路径；删除条目时删除内部副本。
- 测试：新增 `tests/storage.rs` 4 个（数据目录整体搬家后完成文件 / `.fbpart` / 待发送文件仍可用且续传只补缺的字节；导出不覆盖、清理规则、"从 FerryBeam 删除"、
  删除条目连带删除；手机交接、正在传输与还有成员没取走时的保护、转发共享文件；孤儿清理、提醒只发一次），单元测试（路径编码含恶意相对路径）。
  集成测试的源文件改放数据目录之外（数据目录内的文件不能再发送）。
- 结果（macOS）：四个 crate 全量跑 3 次，第 3 次 327 个全部通过；前两次各有一个 `policy_security` 的计时断言失败（`settings_persist_and_switching_to_offline_rebinds`、
  `sender_enforces_both_policies_when_the_path_views_differ`），单独跑该文件 6 次全过；改动前的代码（同一台机器，全量 3 次）也出现过一次
  `settings_persist_and_switching_to_offline_rebinds` 失败，判断是原有的负载相关偶发失败，原因没查。clippy 0、fmt 通过；命令行端冒烟 9/9；桥接层 `cargo test` / clippy 通过。
- 未验证：真机（iPhone / Mac）；Windows 上删除被占用文件后靠孤儿清理的路径；跨卷移交（`send_files_moving` 的复制回退）没有自动化测试。

**双方换了中转后找不到彼此（第十次会话）——线上格式、数据库布局、公开接口都不变**

- 现象（真机）：两端重启后各自选了对方不知道的 home relay，互相拨对方的旧中转 5 分钟连不上。根因：中转变化只在已有连接上宣告。
- 修法：拨号（同步、文件传输、加入）经过"对方宣告的中转 + 本机配置的全部中转"（11.5）。中转的配置约定见第 3 节。
- 没有采用的方向：打开 n0 的 DNS / pkarr 地址发布（会把设备公钥和地址发布到第三方，违反"不依赖第三方地址查询服务"）；
  经服务端交换最新地址（没有服务端时仍然找不到，且增加服务端职责）；让 home relay 尽量沿用上次的（iroh 1.4 按测得的延迟选择，
  没有可用的配置项）。
- 测试：`tests/paths.rs` 新增 `devices_find_each_other_after_both_changed_relays`（两个本地中转、只走中转的两台设备在第一个中转上配对，
  第一个中转停掉后两端重启到第二个中转，各自记得的对方中转都是旧的）：修复前 30 秒内连不上（失败），修复后通过。
  `pairing_falls_back_to_the_direct_address_when_the_relay_is_dead` 改为加入方自己也连不上任何中转（否则现在会经本机配置的中转连上），
  并断言确实先等了中转。
- 结果（macOS）：`tests/paths.rs` 连跑 3 次通过；四个 crate 的 `cargo test` 通过，clippy、fmt 通过；命令行端冒烟 9/9。
  第一次全量运行时 `pairing_sync` 的 `mutual_removal_is_exchanged_in_the_handshake_and_takes_both_out` 失败过一次（30 秒内成员名单没收敛），
  单跑 4 次、整个文件跑 3 次、再次全量运行都通过。这个测试只配了一个中转，本次改动不改变它的拨号地址，所以判断是原有的偶发失败，原因没查。

**配对连接性修复与 macOS 隔离标记（第九次会话）——线上格式、数据库布局不变；公开接口有一处变化**

起因：Mac（公司内网）与 Android 真机（访客 Wi-Fi）端到端测试里的两个配对问题。

- 刚启动时出的票据没有中转地址：`create_pairing_ticket` 改为 `async`，先等连上中转，最多等到网络开始工作后 `ticket_relay_wait`（5 秒）（5.3）。
  新增 `Tuning::ticket_relay_wait`。`network_changed()` 重新开始这段时间窗。
- 网络单向可达时配对失败：根因是 iroh 把握手包发往所有已知地址、对方只在第一个到达的包所在路径上应答（noq-proto 1.4.0
  `Connection::early_discard_packet`：握手确认前，来自其他地址的包按 "unrecognized peer" 丢弃；iroh 1.4.1
  `socket/remote_map/remote_state.rs` 的 `handle_msg_send_datagram`：没有选中路径时发往全部已知地址）。
  `join` 改为先只走中转、`pairing_relay_head_start`（5 秒）后再加直连（11.5）。新增 `Tuning::pairing_relay_head_start`。
  加入方不再把票据里的直连地址记为"记住的地址"，只记真正走通的路径。普通连接的拨号方式不变，影响见 11.5。
- macOS 上收到的文件加隔离标记（11.5a）。
- 测试用开关：`TestOptions::send_limit`（发送方只发到给定偏移，可在运行中调高）。
- 公开接口：`Node::create_pairing_ticket` 由同步改为 `async`。命令行端已加 `.await`；应用桥接层改为 `node.block_on(...)`（不需要重新生成绑定，Dart 侧不变）。
- 测试：新增 `tests/paths.rs`（7 个：单向可达 / 黑洞直连地址时配对走中转、票据的中转不可达时退回直连、单向地址不被记住、
  刚启动的票据带中转、`Offline` 不等待、中转不可达时等待有上限且 `network_changed` 重新计时）；`quarantine` 单元测试 3 个、
  `tests/transfer.rs` 新增 macOS 隔离标记的端到端测试 1 个。`uploads_are_visible_on_the_sending_side` 改用 100 毫秒的发送间隔（上传时间有下限，
  不依赖机器速度）；`download_resumes_after_the_sender_restarts` 改用 `send_limit` 让发送方停在 3 MiB 处、看 `.fbpart` 的实际长度。
- 四个 crate 的 `cargo test` 全部通过，上面两个改过的测试各连跑 5 次通过；clippy、fmt 无问题；应用桥接层 `cargo check` 通过。
  命令行端冒烟（macOS）：完整跑 4 次，3 次 9/9；1 次第 8 项（one-shot 发送后接收方 60 秒内没有开始下载）失败，单独重跑通过。原因未查，
  不确定是否与本次改动有关。
- 未验证：真机上的效果（等主管复测）；Gatekeeper 是否真的弹出检查（只验证了系统把该值读作隔离记录，没有在图形界面里打开文件）。

**第三轮审查后的收紧（第八次会话）——不兼容改动：线上格式和数据库布局再次变化，旧数据目录需删除后重新配对**

- 规则集 Ω 的五条规则不变；按三条原则重做了"不随日志走的成员操作"这一层（13.2–13.5）。
- 删除的机制：散落准入的保留与计数、发起方担保（`vouched`）、配对快照里的成员操作 / 分叉证明、"尾部"的全局条数上限与排序截断、
  拒绝证明的 64 条上限、`NotSynced` 错误、移除一次撤销多个标签、"取最小的两个截止点"的替换规则、退出时的一次性投递（`deliver_now`）、
  被移出时删除未完成下载、握手里对准入的直接摄入。
- 新增的机制：凭证（13.3）、`learned` 与接收门槛（原则三）、版本向量带末尾哈希与分叉发现、"离开中"状态（13.5）、
  加入时在配对连接上取日志并自行求值、"只收不发"会话（仅用于补取签发者日志）、截止点"不可达"标记。
- 线上格式：`OpPayload.learned`（5）；`MemberRemove.tags` 必须恰好一个；`VvEntry.tip`（3）；`SyncHello.removals` 与 `SyncReject.proofs`
  改为 `OpBatch` 组；新帧 `SyncFrame::Certs`（7）；关闭码 6 恢复；`PairResponse` 去掉 `membership` / `vouched` / `forks`，应答之后在同一条流上
  发送日志。数据库布局版本 4（`mops` 改为索引表，新表 `cuts`、`told`，去掉 `mops.vouched`；`pending_stats` 的行在归零时删除）。
- 公开接口：`Node` 方法签名不变。`Circle` 新增字段 `leaving: bool`。错误码：删除 `not_synced`；新增 `not_recognized`、`member_forked`（均仅事件）。
  行为变化：`leave_circle` 可能返回时仍在离开中；被移除后先进入离开中、有成员确认后才换圈；`join` 在确认自己的准入后才返回
  （超时 30 秒）；`respond_pairing_wait` 的确认超时 10 秒改为 30 秒；`remove_member` 最多等 5 秒且不再返回 `not_synced`；
  被移出 / 换圈时未完成的下载保留 `.fbpart`。
- 测试：单元测试 117 个，集成测试 50 个。`store_tests.rs` 的成员部分按本轮重写（19 个）：加入方凭日志确认准入、散落准入无效且不妨碍移除（审查第 1 项）、
  多标签设备完整移除（11）、长链凭证完整交给被移出者（5）、24 × 101 条的凭证全部传到（2）、内容不越过作者所知（4）、作废标签不再接受截止点（9）、
  洪泛有界（3）、对不上的截止点是"不可达"而非"待定"（12）、被截日志乱序到达的代价（8）、等待区统计行不堆积（8）、分叉经末尾哈希被发现（6）、
  超出日志的截止点由被截设备了结、退出持续到成员得知（10），以及 N1、N1b、反制移除、截止点基本行为、随机调度。
  随机调度收敛：3000 组（每组 20–60 步随机投递，随后全员互相连接 6 轮）全部收敛，调试构建耗时 400 秒；随 `cargo test` 默认跑 150 组，环境变量 `FERRYBEAM_SCHEDULES` 可改。
  有界性（调试构建）：3000 个伪造凭证 + 1000 条散落准入分 100 批灌入，结束后成员索引、截止点表、等待区行数与灌入前相同，
  末段 10 批耗时不超过前段的 3 倍 + 0.2 秒（断言）；被截设备的 1499 条操作倒序逐条送达两遍（2998 批，都接不成链）共 0.7 秒。
  `cargo test -p ferrybeam-core` 连跑 3 遍通过；`cargo clippy --all-targets -p ferrybeam-core` 无警告；`cargo fmt --check` 通过；
  `cargo ndk -t arm64-v8a check -p ferrybeam-core` 通过。
  命令行端未改代码即可编译，完整冒烟 8/8 通过（第 4 项续传 3.7 秒）；命令行端自带测试有 1 个因 `devices` 输出多了 `leaving` 键而失败（`tests/cli.rs:269` 的键名断言），需命令行负责人更新。应用桥接层 `cargo check` 无错误。
- 未验证 / 没有做：信箱投递时捎带凭证（13.4）；握手、拒绝帧、凭证帧、"只收不发"会话、离开中的端到端测试只有原有集成测试覆盖到的部分
  （互相移除、被移除设备被拒并得知、新成员经第三方被承认、退出），本轮新增的判定都在存储层和求值层测试；`member_forked` / `not_recognized`
  事件没有端到端测试；真机未验证；应用和命令行尚未适配 `leaving`、新错误码。

**规则集 Ω 与直连恢复（第七次会话）——不兼容改动：线上格式和数据库布局再次变化，旧数据目录需删除后重新配对**

- 成员模型按第二轮审查的结论重做（第 13 节）。删除的机制：`MemberAck` 操作及其自动签发、截止点下界、"反向移除只对移除者有效"的例外、
  成环判定、每对设备 4 条反向移除的保留规则、新成员的"只收不发会话"和关闭码 6、被移除作者分叉日志的替换（原来会删除条目）。
  新增的机制：两个不同截止点即作废、分叉证明、发起方担保（`vouched`）、成组传输的"尾部"、准入链长度上限、签发移除前的自检。
- 与主管给出的规则文本有出入之处及反例见 13.2。
- 线上格式：`OpBody` 去掉 `MemberAck`（字段号 16 / 类型 7 保留不用）；`PairResponse` 去掉 `acks`（7），新增 `vouched`（8）、`forks`（9）；
  同步去掉关闭码 6；握手和拒绝帧的字段不变，含义见 10.3。数据库布局版本 3（`mops.vouched`、新表 `forks` / `dead_pins`，去掉 `acks`；
  新设置项 `bind_port6`）。
- 公开接口：`Node` 方法签名不变。新增错误码 `not_synced`（`Error::NotSynced`，`remove_member` 返回，见 5.2）。`remove_member` 可能等待最多 8 秒。
  行为变化：被移除的设备仍可移除他人（13.5 第 1 条）；两个不同截止点使该设备拉进来的设备出圈（13.5 第 2 条）。
- **对端重启后升回直连慢**（应用工程师报告：1 GB 强杀续传 4 秒变 16–17 秒）。根因有两层，都已在本机复现并定位到代码：
  1. iroh 1.4.1 为每个远端设备维护**一个**被选中的网络路径，由到该设备的所有连接共享，且只在有路径打开 / 关闭时重新选择
     （`socket/remote_map/remote_state.rs` 的 `select_path`；连接关闭时不重选，除非是最后一条）。对端被强杀后，本端残留的旧连接
     （空闲超时前约 30 秒）仍挂着通往对端**旧地址**的路径，选择就一直停在它上面；对端重启后 IPv6 套接字换了端口（原来只固定了 IPv4 端口），
     新连接上没有任何路径与"被选中的四元组"相同。打洞只由客户端一侧的连接发起，而重启方重新拨入后，没重启的一方对它只剩服务端连接，
     自己不会再触发选择。
  2. 新连接上没有被选中的路径时，核心库按保守规则把它判为"中转"（11.4：没有选中路径且存在中转路径 → 中转）；发送方按中转策略不发文件字节。
     于是续传被推迟到下一次路径事件（数秒到数十秒），等满 `relay_grace` 还会询问用户；之后的新传输也可能一直停在"等待直连"。
  修复：（a）IPv6 端口与 IPv4 一样持久化并在重启时复用（`bind_port6`；被占用时放弃该端口而不影响启动），重启后的地址不变；
  （b）握手发现对端实例变了（重启过）时，除替换同步会话外，立即关闭重启前留下的全部传输连接（`PeerSlot::close_leftovers`），
  使下一次路径事件能选到新连接上真实存在的路径。保守判定本身没有放宽。
  数据（同一台 Windows 机器两个命令行实例，300 MiB 文件，下载到 10% 时强杀接收方再启动；时间从"发起重启"算起，其中进程启动约 2.4 秒）：
  修复前，命令行冒烟第 4 项一次为 22.24 秒（等满 15 秒后经用户确认走了中转），紧接着第 6 项的 30 MiB `DirectOnly` 传输停在"等待直连"
  超过 2 分半未恢复；另一次测量里第 1 轮 3.52 秒正常、其后的下一次传输 300 秒内未开始（发送方一直判为中转）。修复后连续 4 轮均为 3.49–3.50 秒，
  发送方全程直连（没有出现 `peer_state: relay`），完整冒烟第 4 项 3.71 秒、第 6 项正常。
  **未验证**：（a）和（b）各自的贡献没有分开测；手机与电脑之间、跨 NAT 的情形没有实测（应用工程师报告的"约 9 秒后回到直连"
  与本机"不恢复"的差别，推测来自对端是否仍有客户端连接触发打洞，未证实）；"同一 Wi-Fi 下状态在直连和中转间跳变"的观察与此机制相符
  （选中路径停在已失效的四元组时，新连接没有选中路径 → 判为中转），但没有在手机上复现验证。
- 测试：单元测试 122 个（`membership::tests` 16 个：规则逐条、N1 / N1b / N7、分叉、伪造哈希、待定与担保、链长上限，每个场景做 40 次乱序
  和重复输入比对；`store_tests` 新增或改写 12 个：N1、N1b、N2 洪泛、N3、N4、N5、N6、分叉证明收敛、分叉上的更低截止点、
  握手出示的准入、反制移除、五批操作的全部 120 种到达顺序）；集成测试 50 个（`lifecycle` 10、`pairing_sync` 9、`policy_security` 8、
  `reconnect` 2、`server_mailbox` 10、`shared` 1、`transfer` 10）。全套连跑 3 遍通过；`cargo clippy --all-targets -p ferrybeam-core` 无警告；
  `cargo fmt --check` 通过。有界性：4000 条伪造的成员操作（任意目标的移除、对真实标签不断变换截止点的移除、铸造身份及其移除）
  分 100 批灌入，调试构建下总计 0.76 秒（含签名），前段 10 批 19.4 毫秒、末段 10 批 19.7 毫秒，最终只多保留 2 条操作，尾部 2 条。
- 未验证 / 已知不足：13.5 各条；没有针对"握手 / 拒绝帧携带伪造证明"的端到端测试（规则在存储层和求值层测试，端到端只有互相移除、
  陌生人与被移除设备被拒、新成员出示准入三项）；`remove_member` 等待同步的 8 秒路径只在存储层测了返回 `NotSynced`；
  应用桥接层是否仍能编译见交付报告；真机未验证。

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

## 16. 收到的文件存应用内部（第十一次会话，已实现）

产品行为、布局、清理规则见 `docs/design.md` 第 14 节。第 1–11 节里相关的地方已同步修改，本节集中说明新增的接口。

### 16.1 存放位置

收到的文件一律存到 `<data_dir>/files/received/`，不可配置（没有下载目录设置）。

### 16.2 数据类型

```rust
pub struct FileItem {
    …                                   // 原有字段不变
    pub local_path: Option<PathBuf>,    // 含义不变（Local：源文件；Done：本机这份文件），内部文件给按当前 data_dir 解析的绝对路径
    pub internal: bool,                 // 新：local_path 在 FerryBeam 内部（data_dir/files/ 下）
    pub stored_at_ms: Option<u64>,      // 新：内部副本出现的时间（下载完成 / 移进内部）；外部文件为 None
    pub exported_at_ms: Option<u64>,    // 新：最近一次 export / mark_exported 的时间
}

pub struct CleanupRule {
    pub older_than: Option<Duration>,   // 只清理 stored_at 早于 (现在 - older_than) 的
    pub exported_only: bool,            // 只清理保存过的（exported_at_ms 非空）
}                                       // 两个条件同时给 = 同时满足；都不给 = 全部内部文件（仍受 14.7 的保护）

pub struct CleanupReport {
    pub files: u64,                     // 删除（dry_run 时：将删除）的文件数
    pub bytes: u64,                     // 释放（将释放）的字节数
    pub busy: u64,                      // 因正在传输而跳过的条目数
    pub kept_for_peers: u64,            // 本机发出、还有接收者可能来取（有投递还是 waiting / mailed / delivered，且写入不超过 delivery_ttl）而保留的条目数（delete_stored 恒为 0）
}

pub struct StorageUsage {
    pub received_files: u64, pub received_bytes: u64,   // 收到的、已完成的内部文件
    pub sent_files: u64,     pub sent_bytes: u64,       // 交给核心库保管的发送文件（手机）
    pub exported_files: u64, pub exported_bytes: u64,   // 上面两类中保存过的（清理"已保存过"可释放的上限）
    pub partial_bytes: u64,                             // 下载中的 .fbpart
    pub total_bytes: u64,                               // FerryBeam 占用：整个数据目录（含数据库、孤儿文件）
    pub volume_free: Option<u64>,                       // 数据目录所在卷的可用空间；查不到为 None
    pub volume_total: Option<u64>,
    pub over_limit: bool,                               // total_bytes > Tuning::storage_warn_used（5 GiB）
    pub low_space: bool,                                // volume_free < volume_total × Tuning::storage_warn_free_percent / 100（10%）
}
```

JSON：`FileItem` 多 `"internal"`、`"stored_at_ms"`、`"exported_at_ms"` 三个键；其余类型字段名即 JSON 键（`older_than` 以秒为单位的整数）。

### 16.3 方法

`async fn send_files_moving(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>>`（手机用）
先把每个路径（文件或文件夹）移进 `<data_dir>/files/sent/<16 位随机十六进制>/`（每次调用一个目录，同名的加序号；同一卷上是改名，
跨卷时复制后删除原件），然后与 `send_files` 完全相同（读文件算哈希、`send_preparing` 事件、返回条目 ID，`rel_path` 以移进后的文件夹名为准）。
条目的 `local_path` 指向内部副本，`internal = true`。**只能传应用自己复制出来的临时文件**——原件会消失。
移交期间（直到条目写入）这个目录不受孤儿清理影响。失败时已移进内部的文件留在 `files/sent/` 下，之后被孤儿清理删除（它们保留原来的修改时间，所以通常是下一次清理；原件不恢复）。跨卷复制成功但原件删不掉（只读位置）时只记警告、照常发送。
错误：同 `send_files`；另有 `InvalidArgument`（路径在数据目录内，或是包含数据目录的文件夹）。路径和接收名单都在移动任何文件之前检查。

`async fn send_files(&self, paths, to)`：行为不变（桌面端，按原位置引用）。新增限制：路径在数据目录内但不在 `files/` 下 → `InvalidArgument`；
在 `files/` 下（转发收到的文件）→ 记相对位置，`internal = true`。

`async fn export(&self, items: Vec<ItemId>, dest_dir: PathBuf) -> Result<Vec<PathBuf>>`
把每个条目在本机的这份文件（`Done` 或 `Local`，内部外部都行）复制到 `dest_dir/<rel_path 的各级目录>/<清洗后的文件名>`，返回目标路径（与 `items` 同序）。
文件夹已存在就合并进去；文件**绝不覆盖**，重名加序号（`a (1).txt`）。macOS 上复制出的文件和本次新建的文件夹打隔离标记（11.5a）。
复制前后核对源文件大小和修改时间与记录一致，复制中途失败删除不完整的目标文件。成功的条目记 `exported_at_ms`，发 `timeline_changed`。
在后台线程复制，耗时与文件大小成正比；不报告进度。任一条目失败即返回错误，之前已成功的保留（并已记录）。
错误：`InvalidArgument`（`dest_dir` 不是绝对路径、`items` 为空）、`NotFound`（条目不存在 / 已删除 / 不是文件）、`InvalidState`（本机没有这份文件或文件已变）、`Io`、`InsufficientSpace`（目标卷剩余空间小于文件大小，或写入中途满了）。

`fn mark_exported(&self, items: Vec<ItemId>) -> Result<()>`
应用自己完成了保存（Android 写入 MediaStore / SAF、iOS 导出面板或存到"照片"）后调用，记录 `exported_at_ms`、发 `timeline_changed`。
本机没有这份文件的条目忽略。错误：`NotFound`（条目不存在或已删除）。

`fn delete_stored(&self, items: Vec<ItemId>) -> Result<CleanupReport>`
"从 FerryBeam 删除"：删除这些条目的内部副本，条目留在时间线上。收到的条目回到 `Remote`（可再 `download`，不会自动重新下载）；
本机发出的条目变为 `SourceUnavailable`（`error_code` 为空，不发 `error` 事件）。外部文件（`internal = false`）不动、不计数；
正在传输的跳过并计入 `busy`。同一个文件还被别的条目引用时（转发）只清记录不删文件。发 `timeline_changed`。错误：`NotFound`（任一条目不存在或已删除，此时什么都不做）。

`fn cleanup(&self, rule: CleanupRule, dry_run: bool) -> Result<CleanupReport>`
按规则批量删除内部副本（规则和保护见 `docs/design.md` 14.7）。`dry_run = true` 只统计不删除。之后顺带清理孤儿文件。
界面的两个按钮：`CleanupRule { older_than: Some(30 天), exported_only: false }`、`CleanupRule { older_than: None, exported_only: true }`。

`fn storage_usage(&self) -> Result<StorageUsage>`
遍历数据目录计算，文件很多时可能要几十毫秒，不要在每帧调用。

### 16.4 事件

| 事件 | 字段 | 触发 |
|---|---|---|
| `storage_warning` | `total_bytes, volume_free: Option<u64>, over_limit, low_space` | 每次下载完成、`delete_stored`、`cleanup` 之后检查；`over_limit` 或 `low_space` 从假变真时发一次（条件解除后再满足会再发）。启动时不发（还没有订阅者），界面启动时读 `storage_usage()` |

`timeline_changed`：`export`、`mark_exported`、`delete_stored`、`cleanup` 涉及一条时带 `item`，多条时为 `None`。

### 16.5 `Tuning` 新增

`storage_warn_used` 5 GiB；`storage_warn_free_percent` 10；`orphan_grace` 1 小时（孤儿文件多久没改动才删）。
`min_free_space` 的检查对象改为数据目录所在的卷。

### 16.6 数据库

`files` 表的 `stored_ms` / `exported_ms` 列，见 `docs/design.md` 14.4（`handed` 表已由 `deliveries` 取代）。布局版本见第 1 节。

### 16.7 给应用的说明（摘要）

- 预览：用 `FileItem.local_path`（只对 `Done` / `Local` 有值）。
- 手机发送：保持现在"先复制到应用自己的临时目录"的做法，然后调 `send_files_moving` 代替 `send_files`；
  iOS 的 `Library/Caches/outbox` 清理逻辑（`lib/state/outbox.dart`）可以删除，删除条目时也不需要再删副本（核心库做）。
- 桌面发送：仍用 `send_files`。
- "保存"：桌面端用 `export(items, 用户选的目录)`；Android（MediaStore）/ iOS（导出面板、"照片"）由应用自己写出，成功后 `mark_exported`。
- 设置页：去掉"文件保存位置"；加"存储空间"（`storage_usage`、`cleanup`）。
- "作为新设备重新开始"会删掉收到的文件，确认框里要说明。
- 约束（预览不受信文件、macOS 隔离标记、Android `FileProvider`）见 `docs/design.md` 14.8。
