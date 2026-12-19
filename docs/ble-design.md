# 蓝牙连接（BLE）设计

状态：2026-11-18 定稿，开发中（分支 `ble`）。本文件是核心库、桥接层、各平台原生代码之间的契约；改契约先改这里。

## 1. 目标与范围

两台设备都没有网络（没有 Wi-Fi、没有流量、不在同一局域网）但离得近时，仍然能配对、发文字、发文件。

- 所有图形端都支持：Android、Windows、iOS、macOS。命令行端不支持。
- 只用低功耗蓝牙（BLE）的 GATT，这是四个平台都有、且都能既当发起方又当被连接方的唯一方式。
  经典蓝牙 iOS 不开放；L2CAP 通道 Windows 没有接口，以后可作为手机之间的提速手段。
- 速度预期每秒几十到一两百 KB。文字、照片、文档可用；大文件能传但慢，第一版不加限制也不加提示。
- 不需要在系统蓝牙设置里配对：链路上跑的是我们自己的加密连接，蓝牙只负责搬运。
- 有别的路可走时不用蓝牙：选路顺序是 局域网 / 打洞直连 > 中转 > 蓝牙。

第一版不做：L2CAP、蓝牙牵线后自动建热点、界面上显示"正在用蓝牙"、按连接方式限制文件大小、
Android 11 及以下（扫描需要定位权限，不值得为它向用户要定位）。

## 2. 总体结构

```
界面 (Dart)                      不变，只多一次权限申请
  │
桥接层 app/rust + app/lib/platform/ble_bridge.dart    把命令和事件原样转发
  │                                   │ MethodChannel "app.ferrybeam/ble"
核心库 crates/ferrybeam-core/src/ble*  原生层（Kotlin / C++ WinRT / Swift）
  识别对端、分片重组、流控、              只管：广播、扫描、连接、收发数据块
  iroh 自定义传输、选路、何时开关蓝牙      不知道对端是谁，不理解数据内容
```

关键决定：**原生层尽量笨**。四个平台各写一份的代码只做"搬运数据块"，所有协议逻辑在核心库里只写一次、
可以脱离真机测试。

蓝牙在 iroh 里是一个自定义传输（`unstable-custom-transports` 功能，接口见 iroh 源码
`src/socket/transports/custom.rs`、示例 `examples/custom-transport.rs`、`src/test_utils/test_transport.rs`）：
它只负责送 QUIC 数据包。配对、同步、文件传输、成员模型全部跑在同一条 QUIC 连接上，不改。
这个接口不受 iroh 的版本兼容保证，`Cargo.toml` 里把 iroh 钉在确切版本。

## 3. 空中协议

### 3.1 GATT

| 项 | 值 |
|---|---|
| 服务 | `1271f6b1-9285-47cf-ad1e-f5071bd2fa4b` |
| RX 特征（发起方写，write without response） | `d78143b4-326f-4bda-abe9-0c05a408d080` |
| TX 特征（被连接方通知，notify） | `71c1dcb9-ae6e-4734-bc2a-9b78960bdea9` |

广播：可连接，只带服务 UUID，不带名字、不带任何设备标识。所有 FerryBeam 设备广播的内容完全相同，
系统自己会轮换蓝牙地址，所以旁人无法靠广播追踪某台设备。代价是连上以后才知道对方是不是自己的设备
（见 3.3）；以后设备多了可以在广播里加轮换的提示来减少无谓的连接。

术语："发起方"（central，GATT 客户端）是扫描到对方并连过去的一方；"被连接方"（peripheral，GATT 服务端）是广播的一方。
每台设备两种角色同时做，两台之间任一方向连上就够用；两个方向都连上时两条链路都留着。

### 3.2 数据块与分片

一条链路是一个有序的数据块通道，每块不超过 `max_chunk`（协商出的 ATT MTU 减 3，核心库再封顶 509；低于 20 的链路直接断开）。
链路上传的是"消息"：QUIC 数据包，或 3.3 的链路控制消息。一条消息切成一个首块加若干后续块，链路上不会交错两条消息。

| 块 | 布局 |
|---|---|
| 首块 | `[类型 1 字节][总长度 2 字节，大端][内容的开头]` |
| 后续块 | `[0x02][内容的下一段]` |

| 类型 | 消息 | 内容 |
|---|---|---|
| `0x01` | QUIC 数据包 | 原样（1200 字节起，上限 65535） |
| `0x10` | `HELLO` | `[版本 = 1][16 字节随机数]`，共 17 字节 |
| `0x11` | `PROOF` | 64 字节 Ed25519 签名 |
| `0x12` | `INTRO` | 32 字节设备 ID |

控制消息同样可以跨块（`max_chunk` 为 20 时 `PROOF` 要 4 块）。

重组：收到首块就丢掉没收完的消息、开始新的；后续块追加到当前消息，超出总长度就丢掉当前消息；没有当前消息时来的后续块丢掉。
其他类型的块忽略，同时丢掉没收完的消息（它后面跟着的后续块不属于任何已知消息）。丢掉的 QUIC 包由 QUIC 重传。
版本不是 1 的 `HELLO` 忽略，这条链路因此认不出人、10 秒后被断开（发布前不做版本协商）。

### 3.3 链路上认人

链路建好后双方互相证明身份，证明通过才把链路记到某台设备名下；这一步全在核心库里。

1. 双方各发 `HELLO{版本, 16 字节随机数}`。
2. 收到对方的 `HELLO` 后回 `PROOF`：用设备私钥签 `"ferrybeam/ble-link-proof/1\0" ‖ 对方随机数 ‖ 自己随机数 ‖ 自己的角色`，
   角色 1 字节：发起方 `0x01`、被连接方 `0x02`。不带设备 ID。
3. 收到的一方用"候选设备"的公钥逐个验签：候选 = 圈里的其他成员 + 正在加入的主机（加入期间，以及加入后同步日志期间）。
   验过了，链路归这台设备。候选集合每秒刷新一次，成员变化时立即刷新；先到的 `PROOF` 在 10 秒内会对新候选重验。
4. 配对时主机不认识新设备：新设备认出主机之后发 `INTRO{自己的设备 ID}`，主机只在有未过期的配对票据时接受，
   并用这个 ID 验第 2 步的签名。经 `INTRO` 认出的设备在成为成员之前保留"等用户回答 + 同步日志 + 30 秒"（默认约 3 分钟），
   过后仍不是成员就断开链路（不禁）。
5. 10 秒内没认出来：发 `Disconnect{ban: true}`，原生层 10 分钟内不再连这个广播者。两边各自执行这个超时
   （Windows 被连接方无法踢掉对端，`Disconnect` 只是作废链路）。
6. 认出的设备不再是候选（被移除、加入失败）：`Disconnect{ban: false}`。

只有认出了人的链路才收发 QUIC 数据包：发送只走自己已认出对方的链路，收到的包只在已认出对方时交给 QUIC。
控制消息排在已排队的控制消息和正在发的那条消息之后、所有还没开始发的数据包之前，所以对端总是先收到 `PROOF`（和 `INTRO`）再收到数据。

性质（供安全审查核对）：
- 不知道设备公钥的人从握手里得不到设备标识（签名不泄露公钥；设备 ID 只发给已验明的配对主机）。
  知道公钥的人（服务端、被移除的旧设备）能认出这台设备在附近，接受。
- 没有私钥冒充不了某台设备，所以外人无法把发给某台设备的蓝牙流量引到自己这里。
- 签名带固定前缀，不会和 TLS 握手、账本操作的签名混用；双方随机数和角色都在签名里，签名不能搬到别的链路、也不能反射回去。
- 有票据时任何人都能用自己的密钥经 `INTRO` 把链路记到自己名下——这只决定包往哪条链路送，配对仍要票据里的秘密。
- 链路认人只决定"数据包往哪条链路送"。成员资格、加密、被移除设备的拒绝，仍由 QUIC 握手和上层协议把关，
  和走 Wi-Fi 时完全一样。蓝牙链路相当于一段不可信的网线。

### 3.4 流控

核心库每条链路最多有 8 块发出去还没确认（`Sent`；原生层发送失败的块也计入 `Sent`）。链路的发送队列最多 48 个数据包，
满了新包直接丢掉，由 QUIC 的拥塞控制降速。原生层自己按系统回调一块一块发。
一台设备有多条认出的链路时，每个包放进排队最少的那条。

内存驱动测试（每块 244 字节、单向 100 KB/s）里一个 300 KB 文件的实测速度约 96 KB/s，即窗口和队列不是瓶颈；
真机上若平台回调到核心库的往返超过约 20 ms，8 块的窗口会成为瓶颈，届时再调大。

## 4. 核心库（`crates/ferrybeam-core`）

公开接口（`src/ble.rs`、`Node::ble_attach / ble_detach / ble_event`、`NodeConfig.enable_ble`）见 `docs/core-api.md` 5.8a，未改。
实现：`src/ble_link.rs`（分片、重组、握手，纯逻辑）、`src/ble_mgr.rs`（链路表、开关策略、iroh 自定义传输与选路）。

- **蓝牙管理器**在节点层（`Inner::ble`），改中转策略重建 iroh 端点时链路不丢。驱动命令经一个专门的任务按序下发，
  核心库调用驱动时不持锁。`ble_attach` / `ble_detach` 直接清空链路表（原生层的 `reset` 不上报 `LinkDown`）。
- **自定义传输**：传输编号 `0x4642_4c45`（"FBLE"），地址 = 编号 + 对端 32 字节设备 ID，本机地址 = 自己的设备 ID。
  地址稳定，所以链路断了重连后 QUIC 连接接着用。发送按设备找排队最少的已认人链路，没有就丢（相当于网络不通）；
  带 GSO 的发送按段切开。`max_transmit_segments` 报最大值：iroh 取所有传输的最小值，报 1 会关掉 IP 传输的 GSO。
  只在 `enable_ble` 时把传输和下面的选路器加进端点，不开蓝牙时 iroh 行为与以前完全相同。
- **拨号**：`Net::peer_addr` 在该设备有已认人的链路时加上蓝牙地址（同步、文件传输都用它）；认人成功时 `kick` 这台设备的拨号循环。
  加入（`pair::join`）时把票据主机登记为候选，蓝牙认出主机就用只含蓝牙地址的 `EndpointAddr` 拨，和现有的拨号并行，谁先成算谁；
  票据没有任何可用地址但蓝牙可用时不再直接报"不可达"。
- **选路**（`TieredPathSelector`）：IP 直连 > 中转 > 蓝牙，跨层立即切换；同层内照搬 iroh 默认选路器
  （`biased_rtt_path_selector.rs`）：RTT 最低者胜，IPv6 有 3 ms 优势，新路径至少快 5 ms 才切换。
  `conn_kind` 里蓝牙算 `Direct`；`selected_path` 的诊断名是 `"ble"`。
- **何时开蓝牙**（每秒评估一次，出票据、加入时立即评估）：已接驱动且（有未过期的配对票据 或 正在加入 或 圈里有成员当前没有活的会话
  或 有会话正走在蓝牙上而它的链路没了）时 `Start`，否则 `Stop`。最后一条让断开的蓝牙链路能马上被找回来，QUIC 连接不用重建。
- **省电**：某台设备的会话连续 2 分钟走在非蓝牙的路上（且会话活着）时，断开它的蓝牙链路（不禁）；只要会话仍在别的路上，
  之后再连上来的链路也在 1 秒内断开（不禁）。原生层断开后 30 秒内不重连同一地址，所以其他成员离线、蓝牙一直开着时，
  反复连接的频率最多每 30 秒一次；不用 `ban` 是因为 Wi-Fi 刚断、会话还没察觉时误断的代价只是这 30 秒，而不是 10 分钟。
  会话只靠蓝牙时从不断它的链路。
- **`Adapter{on:false}`** 视为所有链路失效（清空链路表）。
- **从蓝牙升回 IP——iroh 自己会做，不需要重拨**。查证（iroh 1.4.1 源码 `socket/remote_map/remote_state.rs` + 实验）：
  连接建好后 iroh 通过 QUIC 的 NAT 穿透扩展把双方的 IP 候选地址经现有路径（蓝牙也行）交换，由拨号方发起打洞；
  触发时机是连接建立、对端候选地址变化、本机地址变化（`network_change()` 之后）、此后每 5 秒（候选有变时）以及每 60 秒
  "没有足够好的 IP 路径"检查。打洞成功的 IP 路径加在同一条连接上，选路器把它选为当前路径。
  实验：两个端点都有 IP 传输，只用自定义传输地址拨号，0.5 秒内连接上多出 IP 路径并被选中（IP 优先的选路器下）；
  用 iroh 默认选路器时 IP 路径也建起来了，但因内存传输 RTT 更低被关掉——所以必须用我们自己的分层选路器。
  因此 `network_changed` / mDNS 发现对端时不做额外处理；会话换到 IP 上 2 分钟后蓝牙链路按上一条断开。
- **关闭**：`shutdown` 先关端点（告别包还能走蓝牙），再摘驱动。
- `iroh` 加 `unstable-custom-transports`，版本钉成 `=1.4.1`；另需直接依赖 iroh 未再导出的 `iroh-base`（`CustomAddr`）、
  `noq-udp`（`RecvMeta`）、`n0-watcher`，版本与 iroh 自身所用相同。`app/rust/Cargo.toml` 的 iroh 行同步。

自定义路径的 MTU：iroh 对自定义传输没有特别处理，QUIC 照常从 1200 字节起做 MTU 探测；包多大都按 3.2 切块，所以无需限制。

测试：
- 单元（`ble_link`）：分片 / 重组（各种块大小、截断后恢复、乱序、超长、未知类型忽略），认人握手（成员、配对新设备经 INTRO、
  无票据时 INTRO 无效、陌生人、伪造签名、别的链路 / 角色 / 前缀的签名）。
- 集成 `tests/ble.rs`：内存"无线电"把节点接起来（两边都 `Start` 且"在范围内"才建链路，每块 244 字节、单向约 100 KB/s，可断链），
  节点没有 IP 传输、中转策略 `Offline`：① 只靠蓝牙配对 + 互发文字 + 发 300 KB 文件；② 传到一半断链 4 秒，链路回来后续传完成；
  ③ 有成员离线的设备与一台陌生设备（不在圈里、没有票据）建链路后，10 秒左右链路以 `ban: true` 断开且不再重连。

## 5. 桥接层与 Dart（`app/rust/src/api`、`app/lib`）

Rust 桥接（flutter_rust_bridge）：

```rust
FbConfig.enable_ble: bool
enum FbBleCommand { Start, Stop, Send{link: u32, data: Vec<u8>}, Disconnect{link: u32, ban: bool} }
FbNode::ble_attach(sink: StreamSink<FbBleCommand>)    // 内部实现 BleDriver，把命令推进流
FbNode::ble_detach()
FbNode::ble_adapter(on) / ble_link_up(link, central, max_chunk) / ble_link_down(link)
       / ble_chunk(link, data) / ble_sent(link, count)        // 都是同步、立即返回
```

Dart：`app/lib/platform/ble_bridge.dart` 把上面的流和方法接到 `MethodChannel("app.ferrybeam/ble")`，不含任何逻辑。
`FakeBackend` 下不启用。平台没有实现这个通道（`MissingPluginException`）时静默不启用。

权限（只有 Android、iOS 需要）：不在首次启动时要。第一次满足"打开添加设备页"或"圈里已有其他设备"时申请一次，
记下已问过；用户拒绝后不再自动弹。没有权限时蓝牙静默不可用，其余功能不受影响。不新增界面文案。

## 6. 原生层契约（`MethodChannel "app.ferrybeam/ble"`，标准编解码）

Dart → 原生：

| 方法 | 参数 | 返回 | 说明 |
|---|---|---|---|
| `permission` | 无 | `"granted"` / `"needed"` / `"denied"` / `"unsupported"` | 只查询，不弹窗 |
| `requestPermission` | 无 | `"granted"` / `"denied"` / `"unsupported"` | Android 弹系统权限框；其余平台直接返回 |
| `start` | 无 | null | 开始广播 + 扫描 + 自动连接。幂等。不可用时上报 `adapter{on:false}`，之后变为可用时自动开始 |
| `stop` | 无 | null | 停止广播和扫描，已有链路保留。幂等 |
| `reset` | 无 | null | 停止广播和扫描，断开并忘掉所有链路，清空禁连和退避记录。不必上报 `linkDown`。Dart 在接上核心库之前和摘掉之后各调一次，保证原生层不留着上一个节点的链路 |
| `send` | `{link:int, data:Uint8List}` | null | 入队一块 |
| `disconnect` | `{link:int, ban:bool}` | null | 断开；`ban` 时 10 分钟内不再连这个广播者 |

原生 → Dart（都在平台主线程上发）：

| 方法 | 参数 | 说明 |
|---|---|---|
| `adapter` | `{on:bool}` | 蓝牙可用 / 不可用（关闭、无权限、无适配器）。`false` 表示所有链路已失效 |
| `linkUp` | `{link:int, central:bool, maxChunk:int}` | 链路双向可用 |
| `linkDown` | `{link:int}` | 链路没了 |
| `chunk` | `{link:int, data:Uint8List}` | 收到一块 |
| `sent` | `{link:int, count:int}` | 又有 `count` 块交给了蓝牙协议栈，可以合并上报 |

行为要求：

- `link` 由原生层分配，进程内单调递增、不复用。
- **发起方**：按服务 UUID 过滤扫描；发现广播者后，若未被禁、未在连接中 / 已连接、当前链路数不到 4，就连接。
  连上后协商尽量大的 MTU（Android 请求 517）、发现服务、订阅 TX 的通知，全部成功才上报 `linkUp{central:true}`。
  连接或这些步骤 10 秒没完成就放弃，30 秒内不再试这个地址。
- **被连接方**：提供 3.1 的服务并广播。对方订阅了 TX 的通知时上报 `linkUp{central:false}`，`maxChunk` 取这条连接当时的 MTU 减 3
  （没协商过就是 20）。对方取消订阅或断开时上报 `linkDown`。
- 收：发起方收到 TX 通知、被连接方收到 RX 写入，原样上报 `chunk`。发：发起方写 RX（不要响应），被连接方发 TX 通知；
  每条链路一个先进先出队列，按系统回调一块一块发，发出后上报 `sent`。
- `maxChunk` 上限 509。链路上的数据原生层不解释、不合并、不拆分。
- 发起方的链路断开后（无论谁断的、带不带 `ban`），30 秒内不再连同一个地址，避免核心库为省电断开后马上又被连回来。
- `ban` 是尽力而为：按蓝牙地址记，而系统会轮换地址（约 15 分钟一次），对方连进来用的地址也可能和它广播的不同。
  真正的把关在核心库的认人握手，`ban` 只是减少无谓的连接。
- `maxChunk` 在 `linkUp` 时定死，之后不变。所以发起方必须先协商 MTU 再订阅通知。
- 适配器被关、权限被收回：上报每条链路的 `linkDown` 再上报 `adapter{on:false}`；恢复后若处于 `start` 状态自动重新开始。
- 面向用户的构建里不加任何调试入口；日志不打印数据内容。

各平台：

| 平台 | 文件 | 备注 |
|---|---|---|
| Android | `app/android/.../BleLink.kt`，清单里加 `BLUETOOTH_SCAN`（`neverForLocation`）、`BLUETOOTH_ADVERTISE`、`BLUETOOTH_CONNECT` | 只支持 Android 12（API 31）及以上，更低版本 `permission` 返回 `unsupported` |
| Windows | `app/windows/runner/ble_link.{h,cpp}`（C++/WinRT） | 发起方用 `BluetoothLEAdvertisementWatcher` + `BluetoothLEDevice`；被连接方用 `GattServiceProvider`。无权限概念 |
| iOS / macOS | `app/ios/Runner/BleLink.swift`、`app/macos/Runner/BleLink.swift`（CoreBluetooth，两份内容相同） | 在 Mac 开发机上加进工程、配 `NSBluetoothAlwaysUsageDescription` 和后台模式后编译验证 |

## 7. 验证

- 核心库：第 4 节的单元和集成测试。
- 真机只做一轮必须的：Pixel 8 与这台 Windows 电脑，两边都断开 Wi-Fi（手机无 SIM），蓝牙打开：
  扫码配对 → 双向各发一条文字 → 双向各发一个约 1 MB 的文件 → 关掉再打开一边的蓝牙后还能发。
- iOS / macOS 在 Mac 开发机上编译并和 Android 互测。
- 安全相关（3.3 的握手、签名用途隔离、原生层对外暴露的 GATT 服务）由没参与实现的审查者独立复验。
