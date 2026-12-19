# ferrybeam 命令行端

`crates/ferrybeam-cli`，可执行文件 `ferrybeam`。建立在核心库 `Node` 门面之上（见 `core-api.md`），
平台标识为 `cli`，设备密钥用 `PlainKeyProtector`（不加密，靠文件权限保护）。

```
cargo build --release -p ferrybeam-cli      # → target/release/ferrybeam(.exe)
```

## 1. 两种运行方式

| 方式 | 说明 |
|---|---|
| 常驻 | `ferrybeam run`：保持在线，实时打印事件。期间在其他终端执行的命令自动经本机通道交给它执行。 |
| 临时 | 没有常驻进程时，每条命令自己启动节点 → 执行 → 等送达（最多 `--sync-timeout` 秒）→ 优雅关闭。消息（`text`、`send`、`delete --everywhere`）等的是"交给了每台接收设备"（核心库 `wait_delivered`）；成员变更（`pair`、`rename`、`remove`、`ticket`）等的是在线设备的账本同步（`wait_synced`）。 |

一个数据目录同一时刻只能有一个进程持有节点。命令先找常驻进程，找不到才临时启动节点；若此时恰好有 `run` 正在启动
（数据目录被锁），会再等它的通道最多 5 秒；反过来，`run` 启动时若目录正被某个临时命令占用，最多重试 10 秒。

**只能在常驻模式下用的**：`requests`、`accept`、`reject`（加入请求只存在于持有节点的进程内存里）。
临时模式下的 `ticket` 会自己一直等到配对完成；只有本机已有其他设备时才会有加入请求要回答（`--yes` 自动接受，否则在终端询问）。

**发送方要在线**：文件不复制，对方下载时才从本机读取。临时模式的 `send` 送达后默认继续在线，
等到**这批消息的每个接收设备都取走了每个文件**再退出：以核心库的投递状态为准，每个投递都到了 `delivered`（文件的 `delivered` 即对方有完整文件；对方从本机下完，
或从同一条消息的其他接收设备下完后向本机回报）。投递变成 `expired` / `cancelled` / `refused` 的不再等。
若持续 `--idle-timeout` 秒（默认 15）既没有本机在上传这些文件、也没有任何投递状态变化（例如对方离线、设了手动下载、
`--slow-files never` 在等直连），或按了 Ctrl-C，也会退出，此时 `all_downloaded` 为 `false`。
`--linger <秒>` 改为固定在线这么久；`--linger 0` 送达即退出（对方之后要等本机再上线，或从其他接收设备取）。

### 本机通道

- `run` 监听 `127.0.0.1` 的随机端口，把 `{"port","token","pid"}` 写进 `<数据目录>/cli-daemon.json`。
  该文件先收紧权限再写入令牌：Unix 为 `0600`；Windows 用 `icacls` 去掉继承、只授予当前用户完全控制。
  令牌是 256 位随机数，每次启动重新生成；进程退出时删除文件。
- 握手（先于令牌）：常驻进程异常退出后 `cli-daemon.json` 会残留，端口可能被本机其他用户的程序占用。所以客户端先发
  `{"hello":"<32 字节随机数的十六进制>"}`，对方须回 `{"proof":"<十六进制>"}`，
  `proof = BLAKE3-keyed(K, "server" || hello)`，`K = BLAKE3-derive-key("ferrybeam cli ipc v1", 令牌)`。
  3 秒内没有正确的 `proof` 就不再发送任何东西（令牌和命令都不发），删除这个残留文件，改用临时节点。
  `run` 启动时用同样的握手判断已有文件是否属于一个活着的常驻进程，不是则删除后照常启动。
- 协议：握手通过后客户端发一行 JSON `{"token":…, "command":{"cmd":"text","text":["hi"]}, "sync_timeout":10}`；
  服务端按行回复 `{"type":"out"|"progress"|"ok"|"err", …}`，最后一行是 `ok` 或 `err`。
  第一行不是握手的连接回 `unauthorized` 并关闭。
- 令牌按常数时间比较；不对（或缺失、请求不是合法 JSON）时回 `{"type":"err","error":{"code":"unauthorized",…}}`
  并关闭连接，不执行任何操作。只接受回环地址来的连接。
- 客户端断开（例如 `download` 等待时按 Ctrl-C）时，常驻进程中止为它执行的命令（下载本身不受影响，仍在后台继续）。
- 发现文件存在但端口连不上，或连上了但握手不通过：视为残留，删除文件，改用临时节点。
- 数据目录：Unix 上新建时为 `0700`，`identity.key` 为 `0600`（先建空文件收紧权限，再写入私钥）；Windows 上 `identity.key`
  用 `icacls` 去掉继承、只授予当前用户，收紧失败时不写入私钥、启动失败（`key_protector`）。默认数据目录在 `%APPDATA%` 下，
  该位置默认只有本人可访问。

## 2. 全局参数

| 参数 | 说明 |
|---|---|
| `--data-dir <DIR>` | 数据目录；也可用环境变量 `FERRYBEAM_DATA_DIR`。默认 Windows `%APPDATA%\FerryBeam\cli`，其他系统 `$XDG_DATA_HOME/ferrybeam` 或 `~/.local/share/ferrybeam`。同机多实例各用一个目录。 |
| `--json` | 机器可读输出，见第 4 节。 |
| `--sync-timeout <SECS>` | 临时模式下等待送达的最长时间（消息：交给每台接收设备；成员变更：在线设备同步完），默认 10。 |

环境变量 `FERRYBEAM_NO_OFFICIAL_SERVICES`（设为空和 `0` 以外的值）：不碰 FerryBeam 的官方中转和官方服务端——中转设置为
`official`（没有选过）时改用 iroh 公共中转，服务端地址没有设置时不用服务端；明确设过的值照常生效。测试与开发用：
冒烟脚本、命令行端测试和端到端脚本都设了它（官方服务端每台最多登记 500 台设备）。每次启动节点（包括 `run`）都要带着它。

日志：设置 `RUST_LOG`（例如 `RUST_LOG=ferrybeam_core=debug`）后输出到 stderr；`run` 默认输出核心库的警告。
过滤里总会追加 `ferrybeam_core::QUIET_LOG_DIRECTIVES`（压掉无网络时 mDNS 的告警刷屏），除非 `RUST_LOG` 自己写了 `swarm_discovery` 的级别。

## 3. 命令

条目 ID 可写完整形式 `<作者 64 位十六进制>:<stamp>`，也可写人类输出里显示的短形式（见 3.1）。
同一条消息在所有当事设备上 ID 相同，接收设备可以直接用发送方给出的 ID。
设备可写完整 ID、至少 4 位的 ID 前缀或设备名；找不到时报 `not_member` 并列出已知设备，有歧义（例如两台同名）时报 `usage` 并列出候选。

**发给谁**：`text`、`send` 不给 `--to` 时发给"所有设备"——发送那一刻的全部其他在册成员（之后才加入的设备收不到）；
`--to <设备>` 可重复，只发给这些设备。每条消息只送到接收名单里的设备，其他设备上没有这条消息。
本机还没有其他成员时不能发送（`no_recipients`）。

| 命令 | 作用 |
|---|---|
| `init [--name N] [--policy P]` | 初始化本机身份（名字默认取计算机名；`--policy` 设初始中转策略）。已初始化时只显示信息、忽略参数。 |
| `info` | 本机 ID、名字、中转地址、直连地址、设备圈、服务端状态（`server_status()`：是否配置 / 启用 / 已登记、待投递条数）、设置、是否有常驻进程。 |
| `ticket [--yes] [--timeout S]` | 生成配对票据（文字票据：10 分钟有效、一次性）。常驻模式：立即返回票据；本机已有其他设备时用 `requests` / `accept` 回答，本机只有自己时不需要回答。临时模式：打印票据后等到配对完成（需要确认时询问或 `--yes`），再等对方连上并同步。 |
| `pair <票据>` | 用另一台设备的票据与它配对（2026-11-19 起取代 `join`）。**谁加入谁的设备圈由两台设备自己决定**：本机只有自己时加入对方；本机已有其他设备、对方只有自己时对方加入本机；两台都已有其他设备时失败（`both_in_circles`，先在其中一台 `leave`）；已在同一个圈时 `already_paired`。对方已有其他设备时要等对方确认。 |
| `requests` | 等待回答的加入请求（常驻）。只有别的设备用了本机的票据、而本机已有其他设备时才会有。 |
| `accept <编号>` / `reject <编号>` | 回答加入请求（常驻）。 |
| `devices` | 成员及到每台的连接状态：直连 / 中转 / 离线（JSON 里是核心库的 `ConnState`：`direct` / `relay` / `offline`，另有 `bluetooth`"蓝牙"，命令行端不启用蓝牙所以不会出现），是否已同步；本机处于"离开中"时标出。 |
| `rename <名字>` | 改本机名。 |
| `remove <设备>` | 把设备移出设备圈。 |
| `leave` | 退出设备圈。核心库最多等约 4 秒让某个成员确认；有人确认则本机立即换成单人圈，否则返回时仍处于**离开中**（`leaving: true`）：本机留在原圈，其他设备上线并与本机连上后会得知，之后自动换圈（这需要本机在线，临时模式下请之后再 `run` 或运行任意命令）。 |
| `text <文字…> [--to 设备]…` | 发文字（多个参数用空格连接；单独的 `-` 从标准输入读）。 |
| `send <路径…> [--to 设备]… [--linger S] [--idle-timeout S]` | 发文件或目录（目录递归，保留结构）。临时模式的等待规则见第 1 节。 |
| `timeline [--with 设备 \| --to-all] [--limit N] [--before ID]` | 时间线，新的在前；人类输出按时间正序显示，每条下面一行是接收名单，本机发出的带每台设备的投递状态。不给范围 = 本机持有的全部消息；`--with`：与这台设备的对话（不是发给所有设备、且它是作者或接收者的；已移除但还留有消息的设备也可以写）；`--to-all`：发给"所有设备"的。 |
| `item <ID>` | 单个条目。 |
| `download <ID> [--no-wait] [--allow-relay] [--timeout S] [--to DIR]` | 下载并等到完成（显示进度）。收到的文件存在数据目录的 `files/received/` 下（见下）；`--to DIR`：完成后再复制一份到 `DIR`（等于接着 `export`，不能与 `--no-wait` 同用）。需要确认走中转时：`--allow-relay` 自动同意；否则常驻模式提示你另开终端 `confirm-relay`，临时模式以退出码 6 结束。 |
| `export <ID…> --to DIR` | 把本机持有的文件复制到 `DIR`：文件夹条目按 `rel_path` 重建目录，已有文件不覆盖（重名加序号）；macOS 上收到的文件的副本带隔离标记，Windows 上带 `Zone.Identifier`（ZoneId=3）。FerryBeam 里的那份保留。 |
| `storage` | FerryBeam 占用的空间：收到的文件、保管的待发送文件、其中导出过的、下载中的临时文件、整个数据目录、磁盘剩余；超过 5 GB 或磁盘剩余不足 10% 时提醒。 |
| `cleanup (--older-than-days N \| --exported \| --all) [--dry-run]` | 删除 FerryBeam 保管的文件，时间线条目保留（收到的可以再下载）。`--older-than-days` 与 `--exported` 可同时给（同时满足才删）；不给条件时必须写 `--all`。正在传输的不删；本机发出、还有投递是 `waiting` / `mailed` / `delivered` 且不超过 30 天的不删（`docs/p2p-design.md` 第 9 节）。`--dry-run` 只统计。 |
| `delete-stored <ID…>` | 删除这些条目在 FerryBeam 里保管的文件（条目保留，收到的可以再下载）；不受"还有设备没取走"的保护，正在传输的跳过。原名 `delete-local`，改名是为了不与"只删本机的消息"混淆。 |
| `cancel <ID>` | 取消下载（删除 `.fbpart`）。 |
| `confirm-relay <ID> [--deny]` | 同意走中转；`--deny` 改为等直连。同意的是该文件此刻被挡住的那条慢速线路；文件没有在等待确认时报 `invalid_state`（没有常驻进程在下载它时也是）。 |
| `delete <ID> [--everywhere]` | 默认**只删本机**：本机不再有这条消息（下载取消、FerryBeam 保管的这份文件删除），之后再到达也不会出现；本机是作者时还没送到的投递取消；其他设备不受影响。`--everywhere`：再给这条消息的其他当事设备（作者和接收者中仍在册的）发撤回，它们收到后同样删除；当时离线的设备上线后收到。任何当事设备都可以这样做。 |
| `settings` | 查看设置。 |
| `set [--relay-policy P] [--slow-files F] [--auto-download-limit SIZE] [--relay R] [--server-url URL]` | 修改设置。`P`：`default` / `offline`（用不用服务器；2026-11-19 去掉了 `direct-only`）。`F`：文件经慢速线路（中转、蓝牙）的规则——一个大小（写法同 `SIZE`）= 超过它先询问，默认 `10M`；`unlimited` = 不询问；`never` = 不允许，只在直连时传。`settings` 的 JSON 里是 `slow_files`：字节数、`"unlimited"` 或 `"never"`。`SIZE`：字节数，可带 `K`/`M`/`G`（1024 进制），`none` = 不限，`0` = 全部手动。`R`：`official`（官方中转，即没有选过；不存）/ `iroh-public`（iroh 公共中转）/ 自建中转地址 `https://…`。选了哪个就用哪个，没有回落。`--server-url`：服务端地址 `scheme://host[:port]`，`official` 或空 = 官方服务端（即没有设置；不存）。`info` 的 `server.url` 显示实际在用的服务端。 |
| `run` | 常驻模式。 |
| `stop` | 让常驻进程优雅退出。 |

**收到的文件放在哪里**：收到的文件存在
`<数据目录>/files/received/<作者 ID 前 16 位>-<stamp>/<文件名>`，`item` / `timeline` 输出的 `local_path` 就是它，`internal: true`。
要放到别处用 `export` 或 `download --to`。命令行端发送的文件仍按原位置引用、不复制。

### 3.1 短 ID

条目 ID 的第二段是消息的 `stamp`（作者的混合逻辑时钟：高 48 位是发送时刻的 Unix 毫秒，低 16 位是同一毫秒内的计数），约 18 位十进制。
人类输出显示短形式：

```
<作者 ID 前 8 位>:<发送时刻毫秒数的末 7 位>[.<计数>]
例：3f9a0c12:0797073      同一毫秒里的第 2、3 条（一次 send 的多个文件）：3f9a0c12:0797073.1、3f9a0c12:0797073.2
```

- 匹配规则：作者 ID 以冒号前的十六进制开头（不限长度），且发送时刻毫秒数以冒号后的数字结尾、计数相等（不写 `.计数` 即 0）。
  冒号后超过 13 位数字时按完整 `stamp` 比较，所以 `<作者前缀>:<完整 stamp>` 也可以。完整 ID 不经匹配、直接使用。
- 在本机最近 10 000 条消息里匹配。没有匹配：`not_found`；多于一条：`usage`，并列出候选的完整 ID（最多 10 条），写完整 ID 或更长的前缀 / 短码即可。
- 末 7 位毫秒每 10 000 秒（约 2.8 小时）循环一次，同一作者两条消息的短码相同的概率约为千万分之一；作者前缀区分不同设备。
- 没有用 `stamp` 十进制的末几位：`stamp = 毫秒 << 16 | 计数`，末 6 位每 15.6 秒就重复一轮，相隔整数倍 15.625 秒发出的两条消息会撞上。

## 4. JSON 输出

- 成功：stdout 恰好一行 JSON 对象（形状见下表），退出码 0。
- 失败：stdout 一行 `{"error":{"code":"…","message":"…"}}`，退出码非 0。`code` 是稳定的 snake_case；
  `message` 是给人看的说明（中文概括 + 核心库英文细节），不要解析。
- 例外（多行，每行一个对象，最后一行是结果）：`run`；临时模式的 `ticket`（先一行 `{"ticket","expires_in_secs"}`，配对完成或拒绝后再一行最终结果）；
  `send`（先输出准备阶段的核心库事件 `{"event":"send_preparing","send_id","files_done","files_total","bytes_done","bytes_total"}`，
  开始和结束各一行、期间约每 0.5 秒一行；人类模式下显示为"正在准备发送（计算校验值）"进度写到 stderr）。
- 进度信息只在人类模式下写到 stderr。
- `TimelineItem` 的文件条目带核心库的 `done_path`（本机下载完成时走的路径 `direct` / `relay` / `bluetooth`），人类输出显示为"（经直连）"。
- `TimelineItem` 带 `to_all`、`recipients`（接收名单，含本机时 `is_self: true`）、`deliveries`（仅本机发出的：每台接收设备的投递状态
  `waiting` / `sent` / `delivered` / `expired` / `cancelled` / `refused`，文字和文件相同，见 `core-api.md` 4.1）；文件条目里不再有 `recipients`。
- 嵌套的核心类型（`ServerStatus`、`DeviceInfo`、`Circle`、`Member`、`Settings`、`TimelineItem`、`PairingRequestInfo`、`Event`）
  直接用核心库的 JSON 形状，见 `core-api.md` 第 4、6 节。
- `delivered`（消息：`text`、`send`、`delete`）：`true` 每个投递都已不是 `waiting`（对方确认收到，或已进对方的服务端信箱）；
  `false` 超时还有没送出的（消息已保存，本机下次在线时继续投递）；`null` 没有等待（常驻模式由常驻进程继续投递；只删本机的 `delete`；
  `delete --everywhere` 没有其他在册当事设备，或无法确认撤回，见第 7 节）。
- `synced`（成员变更：`pair`、`ticket`、`rename`、`remove`）：`true` 在线成员都已同步本机账本；`false` 超时未确认（已保存，下次连上自动同步）；
  `null` 没有等待（常驻模式，或圈里没有其他成员）。只表示账本，与消息无关。

| 命令 | 成功时的 JSON |
|---|---|
| `init` | 同 `info`，另加 `"created": bool`（本次是否新建身份） |
| `info` | `{"device": DeviceInfo, "circle_id", "member_count", "leaving": bool, "server": ServerStatus, "settings": Settings, "data_dir", "daemon": bool}` |
| `ticket`（常驻） | `{"ticket", "expires_in_secs"}` |
| `ticket`（临时，最后一行） | `{"ticket", "request": PairingRequestInfo\|null, "accepted": bool, "synced": bool\|null, "paired": {"device", "name"}\|null}`。`request` 为 `null` 表示没有问过（本机只有自己，或是本机加入了对方）；`paired` 是配对上的那台设备，拒绝时为 `null` |
| `pair` | `{"circle": Circle, "synced"}` |
| `requests` | `{"requests": [PairingRequestInfo]}` |
| `accept` / `reject` | `{"request_id", "accepted": bool}`（用 `respond_pairing_wait`：接受时等到对方确认加入才返回；对方中途断开为 `pairing_interrupted`） |
| `devices` | `Circle`：`{"id", "members": [Member], "leaving": bool}`（`leaving` 见 `leave`；成员的 `rtt_ms` 是当前路径的往返毫秒数，离线为 `null`） |
| `rename` | `{"name", "synced"}` |
| `remove` | `{"removed": 设备 ID, "synced"}` |
| `leave` | `{"circle_id", "leaving": bool}`（`leaving: false`：已换成新的单人圈，`circle_id` 是新圈；`true`：仍在离开中，`circle_id` 还是原圈） |
| `text` | `{"id": 条目 ID, "delivered"}` |
| `send` | `{"ids": [条目 ID], "items": [TimelineItem], "total_bytes", "delivered", "all_downloaded": bool\|null}`（`items` 在等待结束后读取，带最终的投递状态；`all_downloaded`：`true` 每个投递都到了 `delivered`；`false` 因空闲超时或 Ctrl-C 提前退出，或有投递变成 `expired` / `cancelled` / `refused`；`null` 没有等待——常驻模式、`--linger`） |
| `timeline` | `{"items": [TimelineItem], "next_before": 条目 ID\|null}`（`next_before` 非空表示可能还有更早的，传给 `--before`） |
| `item` | `TimelineItem` |
| `download` | `{"item": TimelineItem, "elapsed_secs", "resumed_from": 字节}`（`resumed_from`：本次开始时已有的字节数，近似值）；带 `--to` 时另有 `"exported": 路径` |
| `export` | `{"exported": [{"id", "path"}]}`（与参数同序） |
| `storage` | `StorageUsage`（`core-api.md` 第 4 节） |
| `cleanup` | `{"dry_run": bool, "report": CleanupReport}`（`{files, bytes, busy, kept_for_peers}`） |
| `delete-stored` | `{"report": CleanupReport}` |
| `cancel` | `{"id"}` |
| `confirm-relay` | `{"id", "allow": bool}` |
| `delete` | `{"id", "everywhere": bool, "delivered"}`（只删本机时 `delivered` 恒为 `null`） |
| `settings` / `set` | `Settings`（`set` 返回保存后的值） |
| `stop` | `{"stopped": true}` |
| `run` | 第一行 `{"event":"started","device": DeviceInfo,"port","pid"}`；之后每行一个核心库 `Event`（`{"event":"timeline_changed",…}`、发送方的 `{"event":"upload_progress",…}` 等；人类模式下下载和上传进度每条传输约 2 秒打印一行，本机发出的消息投递状态变化时打印"投递 [短 ID] → 设备：状态"；收到 `error` 事件 `not_recognized` 时提示退出后重新配对，`member_forked` 时提示 `ferrybeam remove <设备 ID 前缀>`）；退出时 `{"event":"stopped"}` |

### 错误码

核心库的全部错误码（`core-api.md` 第 7 节）原样透传（例如发送时的 `no_recipients`：本机还没有其他成员；`not_member`：`--to` 里有不是成员的设备；
下载时的 `too_large`：文件超过单文件上限；`insufficient_space`：数据目录所在磁盘的可用空间不足，见 `core-api.md` 11.7），另有命令行端自己的：

| code | 含义 | 退出码 |
|---|---|---|
| `usage` | 参数格式不对（条目 ID、大小、策略等），或条目短 ID / 设备名有歧义（`message` 里列出候选） | 2 |
| `not_initialized` | 数据目录还没有身份，先 `init` | 4 |
| `needs_daemon` | `requests` / `accept` / `reject` 需要常驻进程 | 2 |
| `not_running` | `stop`：没有常驻进程 | 1 |
| `already_running` | 再次 `run` 同一目录 | 5 |
| `unauthorized` | 本机通道令牌不对 | 5 |
| `channel` | 本机通道通信失败 / 建不起来 | 5 |
| `timeout` | `ticket` 等配对或 `download --timeout` 超时 | 3 |
| `relay_confirm_needed` | 临时模式 `download` 需要确认走中转 | 6 |
| `canceled` | 等待中的下载被取消 | 1 |
| `failed` | 下载失败但没有更具体的码 | 1 |

### 退出码

| 码 | 含义 |
|---|---|
| 0 | 成功 |
| 1 | 操作失败（核心库错误等） |
| 2 | 用法或参数错误（含 clap 的解析错误、`invalid_argument`、`invalid_ticket`） |
| 3 | 等待超时 |
| 4 | 尚未初始化 |
| 5 | 本机通道问题、数据目录被占用（`data_dir_locked`） |
| 6 | 需要用户处理（例如需确认走中转） |

## 5. 例子

```sh
# 两台设备（同机测试时用两个数据目录）
ferrybeam --data-dir ./a init --name 电脑
ferrybeam --data-dir ./b init --name 笔记本
ferrybeam --data-dir ./a run                    # 终端 1
ferrybeam --data-dir ./a ticket                 # 终端 2：拿到票据
ferrybeam --data-dir ./b pair 'ferrybeam:pair:…' # 终端 3：a 只有自己时直接完成
ferrybeam --data-dir ./a requests               # 终端 2：a 已有其他设备时才有请求
ferrybeam --data-dir ./a accept 1
ferrybeam --data-dir ./b text 你好               # 临时模式：发给所有设备，等送达后退出
ferrybeam --data-dir ./b text --to 电脑 只给电脑    # 只发给"电脑"
ferrybeam --data-dir ./a timeline
ferrybeam --data-dir ./a timeline --with 笔记本      # 与"笔记本"的对话
ferrybeam --data-dir ./b send ./照片 --linger 60
ferrybeam --data-dir ./a delete 3f9a0c12:0797073     # 只删这台设备上的
ferrybeam --data-dir ./a delete 3f9a0c12:0797073 --everywhere   # 从所有当事设备删除
ferrybeam --data-dir ./a --json timeline --limit 5
```

## 6. 冒烟测试

`crates/ferrybeam-cli/smoke/smoke.py`（只用 Python 标准库）在本机起多个数据目录的实例，覆盖配对、双向文字、
大文件哈希与吞吐、杀进程续传、目录发送（收到后在数据目录内、`export` 重建目录结构、`storage` / `cleanup --dry-run`）、
`DirectOnly` / `Offline` 策略、成员移除、临时模式、退出（场景 1–9，发给"所有设备"），以及点对点消息（场景 10–13，第三台实例 F）：
只发给 B 时 F 没有这条消息、`download` 得到 `not_found`；发给 B 和 F、B 下完后 A 退出，F 从 B 取到且哈希一致，A 再上线后投递变 `delivered`；
B 离线时 A 发的文字停在 `waiting`，B 上线后 `delivered`；`delete` 只影响本机，`delete --everywhere` 之后各当事设备都没有（含当时离线、之后才上线的）。
所有实例都设 `FERRYBEAM_NO_OFFICIAL_SERVICES=1`，不连官方中转和服务端（所以投递不会因进信箱而变成 `sent`）。

```sh
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py [--bin 可执行文件] [--big-mb 150] [--only 1,3,4] [--keep]
```

### 等待时间

`pair`、`accept`、`remove`、`leave` 在命令行端没有自己的超时，等多久完全由核心库决定（`pair` 确认准入最多 30 秒，对方要问用户时另加最多约 2 分钟；
`accept` 用 `respond_pairing_wait`，最多 30 秒；`remove` 最多约 5 秒；`leave` 最多约 4 秒），之后临时模式再按 `--sync-timeout` 等送达。
临时模式 `ticket --timeout` 只限制"等配对"这一段。

### 数据库布局不一致的数据目录

发布前不做数据库迁移。数据库布局与当前版本不一致时，任何命令都返回 `storage` 错误，`message` 说明需要删除整个数据目录、
重新 `init` 并重新配对，并给出目录路径。

## 7. 已知限制

- 临时模式 `send` 的空闲判断只看本机的上传和投递状态变化：接收设备正在从另一台接收设备下载（本机看不到进度）时，
  若超过 `--idle-timeout` 才下完，本机会先退出（`all_downloaded: false`）；对方下完后会在下次与本机连上时回报。
- 临时模式 `delete --everywhere` 用核心库返回的撤回编号等它送达；没有其他当事设备可通知时不等待，`delivered` 为 `null`。
- 只删本机的 `delete` 不发送任何东西，所以不等待。
- `download` 输出里的 `resumed_from` 取第一条"下载中"进度事件或数据库里的进度，是近似值。
- 本机通道没有命令级的并发限制；同一时刻多个客户端的命令在常驻进程里并发执行。
- 短 ID 只在本机最近 10 000 条消息里匹配（3.1）。
- `send` 的准备进度按"本次调用后出现的第一个 `send_id`"认领；同一常驻进程里几乎同时发起两次 `send` 时，进度可能显示到另一次上。
- `member_forked` 的建议命令里的设备 ID 前缀取自核心库英文 `message`，格式变了就只显示占位符。
