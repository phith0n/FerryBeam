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
| 临时 | 没有常驻进程时，每条命令自己启动节点 → 执行 → 等操作送达在线设备（最多 `--sync-timeout` 秒）→ 优雅关闭。 |

一个数据目录同一时刻只能有一个进程持有节点。命令先找常驻进程，找不到才临时启动节点；若此时恰好有 `run` 正在启动
（数据目录被锁），会再等它的通道最多 5 秒；反过来，`run` 启动时若目录正被某个临时命令占用，最多重试 10 秒。

**只能在常驻模式下用的**：`requests`、`accept`、`reject`（加入请求只存在于持有节点的进程内存里）。
临时模式下的 `ticket` 会自己一直等加入请求（`--yes` 自动接受，否则在终端询问）。

**发送方要在线**：文件不复制，对方下载时才从本机读取。临时模式的 `send` 送达后默认继续在线，
根据核心库的上传进度（`upload_progress` 事件 / `uploads()`）等到**送达时在线的每台设备都把每个文件下载完**再退出。
只有"上传完成"才算送达：期间掉线的设备**不算**下载完，仍在等待之列（临时进程刚启动时对方常会短暂显示离线一下，
随后才开始下载）；它真的不回来时由空闲超时结束等待。若持续 `--idle-timeout` 秒（默认 15）没有任何设备在下载这些文件
（例如对方掉线、设了手动下载、`DirectOnly` 在等直连），或按了 Ctrl-C，也会退出，此时 `all_downloaded` 为 `false`。
`--linger <秒>` 改为固定在线这么久；`--linger 0` 送达即退出（对方之后要等本机再上线）。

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
| `--sync-timeout <SECS>` | 临时模式下等待操作送达在线设备的最长时间，默认 10。 |

环境变量 `FERRYBEAM_NO_OFFICIAL_SERVICES`（设为空和 `0` 以外的值）：不碰 FerryBeam 的官方中转和官方服务端——中转设置为
`official`（没有选过）时改用 iroh 公共中转，服务端地址没有设置时不用服务端；明确设过的值照常生效。测试与开发用：
冒烟脚本、命令行端测试和端到端脚本都设了它（官方服务端每台最多登记 500 台设备）。每次启动节点（包括 `run`）都要带着它。

日志：设置 `RUST_LOG`（例如 `RUST_LOG=ferrybeam_core=debug`）后输出到 stderr；`run` 默认输出核心库的警告。
过滤里总会追加 `ferrybeam_core::QUIET_LOG_DIRECTIVES`（压掉无网络时 mDNS 的告警刷屏），除非 `RUST_LOG` 自己写了 `swarm_discovery` 的级别。

## 3. 命令

条目 ID 可写完整形式 `<64 位十六进制>:<序号>`，也可写人类输出里显示的短形式 `<ID 前缀>:<序号>`（在最近的时间线里匹配）。
设备可写完整 ID、至少 4 位的 ID 前缀或设备名。

| 命令 | 作用 |
|---|---|
| `init [--name N] [--policy P]` | 初始化本机身份（名字默认取计算机名；`--policy` 设初始中转策略）。已初始化时只显示信息、忽略参数。 |
| `info` | 本机 ID、名字、中转地址、直连地址、设备圈、服务端状态（`server_status()`：是否配置 / 启用 / 已登记、待投递条数）、设置、是否有常驻进程。 |
| `ticket [--yes] [--timeout S]` | 生成配对票据（10 分钟有效、一次性）。常驻模式：立即返回票据，用 `requests` / `accept` 回答。临时模式：打印票据后等待加入请求，接受后等新设备连上并同步。 |
| `join <票据>` | 加入对方的设备圈；对方确认后返回。 |
| `requests` | 等待回答的加入请求（常驻）。 |
| `accept <编号>` / `reject <编号>` | 回答加入请求（常驻）。 |
| `devices` | 成员及到每台的连接状态：直连 / 中转 / 离线，是否已同步；本机处于"离开中"时标出。 |
| `rename <名字>` | 改本机名。 |
| `remove <设备>` | 把设备移出设备圈。 |
| `leave` | 退出设备圈。核心库最多等约 4 秒让某个成员确认；有人确认则本机立即换成单人圈，否则返回时仍处于**离开中**（`leaving: true`）：本机留在原圈，其他设备上线并与本机连上后会得知，之后自动换圈（这需要本机在线，临时模式下请之后再 `run` 或运行任意命令）。 |
| `text <文字…>` | 发文字（多个参数用空格连接；单独的 `-` 从标准输入读）。 |
| `send <路径…> [--linger S] [--idle-timeout S]` | 发文件或目录（目录递归，保留结构）。临时模式的等待规则见第 1 节。 |
| `timeline [--limit N] [--before ID]` | 时间线，新的在前；人类输出按时间正序显示。 |
| `item <ID>` | 单个条目。 |
| `download <ID> [--no-wait] [--allow-relay] [--timeout S] [--to DIR]` | 下载并等到完成（显示进度）。收到的文件存在数据目录的 `files/received/` 下（见下）；`--to DIR`：完成后再复制一份到 `DIR`（等于接着 `export`，不能与 `--no-wait` 同用）。需要确认走中转时：`--allow-relay` 自动同意；否则常驻模式提示你另开终端 `confirm-relay`，临时模式以退出码 6 结束。 |
| `export <ID…> --to DIR` | 把本机持有的文件复制到 `DIR`：文件夹条目按 `rel_path` 重建目录，已有文件不覆盖（重名加序号）；macOS 上收到的文件的副本带隔离标记，Windows 上带 `Zone.Identifier`（ZoneId=3）。FerryBeam 里的那份保留。 |
| `storage` | FerryBeam 占用的空间：收到的文件、保管的待发送文件、其中导出过的、下载中的临时文件、整个数据目录、磁盘剩余；超过 5 GB 或磁盘剩余不足 10% 时提醒。 |
| `cleanup (--older-than-days N \| --exported \| --all) [--dry-run]` | 删除 FerryBeam 保管的文件，时间线条目保留（收到的可以再下载）。`--older-than-days` 与 `--exported` 可同时给（同时满足才删）；不给条件时必须写 `--all`。正在传输的、本机发出且还有成员没取走的不删（规则见 `design.md` 14.7）。`--dry-run` 只统计。 |
| `delete-local <ID…>` | 删除这些条目在 FerryBeam 里保管的文件（条目保留）；不受"还有成员没取走"的保护，正在传输的跳过。 |
| `cancel <ID>` | 取消下载（删除 `.fbpart`）。 |
| `confirm-relay <ID> [--deny]` | 同意走中转；`--deny` 改为等直连。 |
| `delete <ID>` | 对全圈删除条目。 |
| `settings` | 查看设置。 |
| `set [--relay-policy P] [--auto-download-limit SIZE] [--relay R] [--server-url URL]` | 修改设置。`P`：`default` / `direct-only` / `offline`。`SIZE`：字节数，可带 `K`/`M`/`G`（1024 进制），`none` = 不限，`0` = 全部手动。`R`：`official`（官方中转，即没有选过；不存）/ `iroh-public`（iroh 公共中转）/ 自建中转地址 `https://…`。选了哪个就用哪个，没有回落。`--server-url`：服务端地址 `scheme://host[:port]`，`official` 或空 = 官方服务端（即没有设置；不存）。`info` 的 `server.url` 显示实际在用的服务端。 |
| `run` | 常驻模式。 |
| `stop` | 让常驻进程优雅退出。 |

**收到的文件放在哪里**：收到的文件存在
`<数据目录>/files/received/<作者 ID 前 16 位>-<序号>/<文件名>`，`item` / `timeline` 输出的 `local_path` 就是它，`internal: true`。
要放到别处用 `export` 或 `download --to`。命令行端发送的文件仍按原位置引用、不复制。

## 4. JSON 输出

- 成功：stdout 恰好一行 JSON 对象（形状见下表），退出码 0。
- 失败：stdout 一行 `{"error":{"code":"…","message":"…"}}`，退出码非 0。`code` 是稳定的 snake_case；
  `message` 是给人看的说明（中文概括 + 核心库英文细节），不要解析。
- 例外（多行，每行一个对象，最后一行是结果）：`run`；临时模式的 `ticket`（先一行 `{"ticket","expires_in_secs"}`，接受或拒绝后再一行最终结果）；
  `send`（先输出准备阶段的核心库事件 `{"event":"send_preparing","send_id","files_done","files_total","bytes_done","bytes_total"}`，
  开始和结束各一行、期间约每 0.5 秒一行；人类模式下显示为"正在准备发送（计算校验值）"进度写到 stderr）。
- 进度信息只在人类模式下写到 stderr。
- `TimelineItem` 的文件条目带核心库的 `done_path`（本机下载完成时走的路径 `direct` / `relay`），人类输出显示为"（经直连）"。
- 嵌套的核心类型（`ServerStatus`、`DeviceInfo`、`Circle`、`Member`、`Settings`、`TimelineItem`、`PairingRequestInfo`、`Event`）
  直接用核心库的 JSON 形状，见 `core-api.md` 第 4、6 节。
- `synced`：`true` 已确认送达所有在线成员；`false` 超时未确认（内容已保存，下次连上自动同步）；
  `null` 没有等待（常驻模式由常驻进程继续同步，或圈里没有其他成员）。

| 命令 | 成功时的 JSON |
|---|---|
| `init` | 同 `info`，另加 `"created": bool`（本次是否新建身份） |
| `info` | `{"device": DeviceInfo, "circle_id", "member_count", "leaving": bool, "server": ServerStatus, "settings": Settings, "data_dir", "daemon": bool}` |
| `ticket`（常驻） | `{"ticket", "expires_in_secs"}` |
| `ticket`（临时，最后一行） | `{"ticket", "request": PairingRequestInfo, "accepted": bool, "synced": bool\|null}` |
| `join` | `{"circle": Circle, "synced"}` |
| `requests` | `{"requests": [PairingRequestInfo]}` |
| `accept` / `reject` | `{"request_id", "accepted": bool}`（用 `respond_pairing_wait`：接受时等到对方确认加入才返回；对方中途断开为 `pairing_interrupted`） |
| `devices` | `Circle`：`{"id", "members": [Member], "leaving": bool}`（`leaving` 见 `leave`；成员的 `rtt_ms` 是当前路径的往返毫秒数，离线为 `null`） |
| `rename` | `{"name", "synced"}` |
| `remove` | `{"removed": 设备 ID, "synced"}` |
| `leave` | `{"circle_id", "leaving": bool}`（`leaving: false`：已换成新的单人圈，`circle_id` 是新圈；`true`：仍在离开中，`circle_id` 还是原圈） |
| `text` | `{"id": 条目 ID, "synced"}` |
| `send` | `{"ids": [条目 ID], "items": [TimelineItem], "total_bytes", "synced", "all_downloaded": bool\|null}`（`all_downloaded`：`true` 送达时在线的每台设备都确实下载完了每个文件（以发送方的上传完成为准）；`false` 因空闲超时（包括有设备掉线没回来）或 Ctrl-C 提前退出、或送达时没有在线设备；`null` 没有等待——常驻模式、`--linger`、圈里没有其他成员） |
| `timeline` | `{"items": [TimelineItem], "next_before": 条目 ID\|null}`（`next_before` 非空表示可能还有更早的，传给 `--before`） |
| `item` | `TimelineItem` |
| `download` | `{"item": TimelineItem, "elapsed_secs", "resumed_from": 字节}`（`resumed_from`：本次开始时已有的字节数，近似值）；带 `--to` 时另有 `"exported": 路径` |
| `export` | `{"exported": [{"id", "path"}]}`（与参数同序） |
| `storage` | `StorageUsage`（`core-api.md` 第 4 节） |
| `cleanup` | `{"dry_run": bool, "report": CleanupReport}`（`{files, bytes, busy, kept_for_peers}`） |
| `delete-local` | `{"report": CleanupReport}` |
| `cancel` | `{"id"}` |
| `confirm-relay` | `{"id", "allow": bool}` |
| `delete` | `{"id", "synced"}` |
| `settings` / `set` | `Settings`（`set` 返回保存后的值） |
| `stop` | `{"stopped": true}` |
| `run` | 第一行 `{"event":"started","device": DeviceInfo,"port","pid"}`；之后每行一个核心库 `Event`（`{"event":"timeline_changed",…}`、发送方的 `{"event":"upload_progress",…}` 等；人类模式下下载和上传进度每条传输约 2 秒打印一行；收到 `error` 事件 `not_recognized` 时提示退出后重新配对，`member_forked` 时提示 `ferrybeam remove <设备 ID 前缀>`）；退出时 `{"event":"stopped"}` |

### 错误码

核心库的全部错误码（`core-api.md` 第 7 节）原样透传（例如下载时的 `too_large`：文件超过单文件上限；`insufficient_space`：
数据目录所在磁盘的可用空间不足，见 `core-api.md` 11.7），另有命令行端自己的：

| code | 含义 | 退出码 |
|---|---|---|
| `usage` | 参数格式不对（条目 ID、大小、策略等） | 2 |
| `not_initialized` | 数据目录还没有身份，先 `init` | 4 |
| `needs_daemon` | `requests` / `accept` / `reject` 需要常驻进程 | 2 |
| `not_running` | `stop`：没有常驻进程 | 1 |
| `already_running` | 再次 `run` 同一目录 | 5 |
| `unauthorized` | 本机通道令牌不对 | 5 |
| `channel` | 本机通道通信失败 / 建不起来 | 5 |
| `timeout` | `ticket` 等请求或 `download --timeout` 超时 | 3 |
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
ferrybeam --data-dir ./b join 'ferrybeam:pair:…' # 终端 3：等待确认
ferrybeam --data-dir ./a requests               # 终端 2
ferrybeam --data-dir ./a accept 1
ferrybeam --data-dir ./b text 你好               # 临时模式：等送达后退出
ferrybeam --data-dir ./a timeline
ferrybeam --data-dir ./b send ./照片 --linger 60
ferrybeam --data-dir ./a --json timeline --limit 5
```

## 6. 冒烟测试

`crates/ferrybeam-cli/smoke/smoke.py`（只用 Python 标准库）在本机起多个数据目录的实例，覆盖配对、双向文字、
大文件哈希与吞吐、杀进程续传、目录发送（收到后在数据目录内、`export` 重建目录结构、`storage` / `cleanup --dry-run`）、
`DirectOnly` / `Offline` 策略、成员移除、临时模式、退出。

```sh
cargo build --release -p ferrybeam-cli
python crates/ferrybeam-cli/smoke/smoke.py [--big-mb 150] [--only 1,3,4] [--keep]
```

### 等待时间

`join`、`accept`、`remove`、`leave` 在命令行端没有自己的超时，等多久完全由核心库决定（`join` 确认准入最多 30 秒；
`accept` 用 `respond_pairing_wait`，最多 30 秒；`remove` 最多约 5 秒；`leave` 最多约 4 秒），之后临时模式再按 `--sync-timeout` 等送达。
临时模式 `ticket --timeout` 只限制"等加入请求"这一段。

### 数据库布局不一致的数据目录

发布前不做数据库迁移。数据库布局与当前版本不一致时，任何命令都返回 `storage` 错误，`message` 说明需要删除整个数据目录、
重新 `init` 并重新配对，并给出目录路径。

## 7. 已知限制

- 临时模式 `send` 只等送达时在线的设备；它们若已从别的成员拿到文件（不经本机），本机收不到"上传完成"，要等空闲超时才退出。
- 被动的上传进度按传输流报告；事件过多（`lagged`）时可能漏掉"完成"，同样靠空闲超时兜底。
- `download` 输出里的 `resumed_from` 取第一条"下载中"进度事件或数据库里的进度，是近似值。
- 本机通道没有命令级的并发限制；同一时刻多个客户端的命令在常驻进程里并发执行。
- 时间线里的短 ID 只在最近 10 000 条里匹配。
- `send` 的准备进度按"本次调用后出现的第一个 `send_id`"认领；同一常驻进程里几乎同时发起两次 `send` 时，进度可能显示到另一次上。
- `member_forked` 的建议命令里的设备 ID 前缀取自核心库英文 `message`，格式变了就只显示占位符。
