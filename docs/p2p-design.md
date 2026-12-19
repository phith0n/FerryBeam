# 点对点消息模型设计

2026-11-18 定稿，老板已确认第 15 节的六项（都按建议）。本文取代 `docs/design.md` 第 4、5 节里"整个圈共用一条时间线"的部分，以及 `docs/core-api.md` 里与之对应的接口。
按本文实现；实现完成后把内容并入 `core-api.md` / `app.md` / `cli.md`，本文只保留决策和理由。

发布前不做任何兼容：线上格式、数据库布局、公开接口都直接改，所有测试设备删数据目录后重新配对。

## 0. 一页摘要

**改什么**：现在每条文字 / 文件都写进作者的日志，同步给圈里每一台设备。改成：每条消息写明发给哪几台设备，只送到这些设备；
"发给所有设备"就是把当时在册的其他设备全部写进接收名单。消息不再进日志，日志只剩成员变更和设备信息。

**不改什么**：身份、配对、设备圈、成员模型（规则集 Ω，`core-api.md` 第 13 节）、连接与中转策略、文件传输的字节协议与续传、
内部存储（`design.md` 第 14 节）、服务端的全部接口。

**对用户的变化（老板已确认，见第 15 节）**：

1. 每台设备只有自己发出的和别人发给它的消息；新加入的设备看不到以前的消息。
2. 删除分成两个动作：只删这台设备上的；从所有设备删除。
3. 界面从"一条时间线"改为"每台设备一个对话"，另有一个"所有设备"对话。只有两台设备时没有列表，直接是唯一的对话。
4. 发出的每条消息显示每台接收设备的状态：等待对方上线 / 已发出 / 已送达（文件另有"已收到"）。
5. 一直没能发出的消息（对方始终不在线、又进不了服务器信箱）保留 30 天，之后标为"未送达"、不再重试。
6. 只有一台设备（还没配对）时不能发送。

**顺带得到的好处**：消息不再受成员同步的牵连（今天某个成员的日志接不上时，它后面的消息全部不可见）；离线信箱里消息先到后到都能立即显示；
丢失的设备上只有发给过它的内容。

## 1. 术语

| 词 | 含义 |
|---|---|
| 成员账本 | 每台设备一条带签名的哈希链日志，只记成员变更和设备信息。就是现在的"日志"去掉消息之后剩下的部分 |
| 消息 | 一条文字、一个文件条目，或一条"撤回"。由作者签名，写明接收名单，不进账本 |
| 接收名单 | 消息里写明的接收设备（1–64 台，不含作者） |
| 当事设备 | 一条消息的作者加上接收名单里的设备 |
| 投递 | 把一条消息送到接收名单里的某一台设备。每条消息对每台接收设备各有一个投递状态 |
| 对话 | 界面上的分组：与某台设备的对话，或"所有设备"对话。核心库只提供按范围查询，不存"对话"这个对象 |

## 2. 总体结构

```
成员账本（不变的机制）            消息（新）
  MemberAdd / MemberRemove          Text / File / Retract
  DeviceInfo                        作者签名，带接收名单
  哈希链，全员同步                  只在作者与接收设备之间传递
        │                                  │
        ▼                                  ▼
  谁是成员（规则集 Ω）  ──决定──▶  可以发给谁、接受谁的消息、给谁提供文件
```

- 两者共用同一条到每个成员的长期连接（原"同步连接"）：先交换账本，再发消息。
- 消息的传递只有两条路：作者与接收设备之间的直接连接，或作者投进接收设备的服务端信箱。**没有第三台设备转交消息**。
- 文件字节仍由接收方拉取；来源是作者，或同一条消息的其他接收设备（它们本来就该有这个文件）。

## 3. 成员账本的变化

规则集 Ω、凭证、分叉证明、离开中、握手与拒绝帧的全部规则**不改**。只做减法：

- `OpBody` 去掉 `Text`、`File`、`Delete` 三种（字段号 10、11、12 保留不用）。账本里只有 `MemberAdd`、`MemberRemove`、`DeviceInfo`，
  以及只带 `learned` 的空操作。
- `learned`（原则三）保持原样。它原来的用途是"已得知移除的设备之后写的内容，不会经由尚未得知的设备流到被移除的设备"；
  内容搬出账本后，这条保证改由第 7、9 节的规则给出（作者只发给自己认定的在册成员，文件只提供给接收名单里的在册成员）。
  `learned` 本身是否还需要，留给之后的审查决定，本次不动，避免在同一次改动里既改成员规则又改消息通道。
- 规则 5（已出圈作者的内容接收到截止点为止）此后只作用于账本里的成员操作和设备信息。
- `join` 失败回滚时"已下载了文件的作者整条保留"的例外删除（账本里不再有文件条目）。
- `Store::ingest` 不再产生时间线条目；`items`、`tombstones` 两张表由第 10 节的表取代。
- `wait_synced`、`Member.in_sync` 含义不变，但只表示账本已同步，不再表示消息已送达（见 11.3 的 `wait_delivered`）。

设备圈切换时（加入别的圈、被移出、退出）：本机已有的消息全部保留在本机；发给旧圈成员、还没送到的投递全部取消。
不再有"本机时间线内容同步到新圈"。

## 4. 消息

### 4.1 格式

```
SignedMsg { payload: bytes, signature: bytes(64) }
签名 = Ed25519(作者私钥, "ferrybeam/msg/1\0" || payload)

MsgPayload {
  1  circle_id   bytes(16)      // 发出时所在的圈
  2  author      bytes(32)
  3  stamp       uint64         // 作者的混合逻辑时钟，见 4.2
  4  recipients  repeated bytes(32)   // 1–64 个，升序、无重复、不含 author
  5  to_all      bool           // 作者选的是"所有设备"。只影响显示和对话归属，没有别的含义
  body（三选一）
  10 Text    { text }                                   // 上限 1 MiB，同现在
  11 File    { name, size, mime, batch_id, rel_path, blake3(32) }   // 字段与现在的 FileBody 相同，去掉 recipients
  12 Retract { target_author(32), target_stamp }        // 撤回，见第 8 节
}
```

保存和核对时原样保留 `payload` 字节。不认识的 `body` 照常收下并确认，但没有本地效果、不显示。

所有接收设备拿到的是同一条签名消息，所以每台接收设备都知道这条消息还发给了谁。这是有意的：
同一条消息的接收设备之间要互相提供文件（第 9 节），界面也要能显示"也发给了 X"。

### 4.2 标识与顺序

- `ItemId { author, seq }` 的形状和文本表示（`<作者十六进制>:<十进制>`）不变，但 `seq` 的含义改为**这条消息的 `stamp`**，不再是日志位置。
  作者的时钟已经持久化（`meta.hlc`）且严格递增，所以 `(author, stamp)` 在作者名下唯一。
  一次发送多个文件时每个文件各取一个 `stamp`。
- 收到消息时本机时钟照旧跟进对方的 `stamp`（因果顺序：先收到、后回复的一定排在后面）。
- 时间线顺序仍是 `(stamp, author)` 升序，发送方和接收方看到的顺序相同。
  后果：离线期间别人发来的消息，上线后按它发出的时间插进时间线，不一定在最底下；界面用"新消息"提示补足（第 12 节）。
- 账本操作仍用自己的 `(author, seq)`（日志位置），与 `ItemId` 不再是同一个编号空间；账本操作不对外暴露 `ItemId`。
- 同一条消息在所有当事设备上的 `ItemId` 相同（接收方可以用发送方给出的 ID 查询，现有脚本依赖这一点）。
- 代价：`stamp` 是 18 位左右的数字，命令行的短 ID 和 `files/received/<作者前 16 位>-<stamp>/` 目录名都会变长（12.4）。
  没有改用"每个作者一个从 1 递增的计数器"，是因为计数器在数据目录被旧副本还原后会重复，重复的 ID 会让新消息被当成已收到而丢掉；
  时钟只在"还原旧副本且系统时间倒退"时才可能重复。

### 4.3 "发给所有设备"

`SendTo::All` 在发送那一刻展开成"本机认定的全部其他在册成员"，写进 `recipients`，并置 `to_all = true`。
之后才加入的设备不在名单里，不会补发。没有其他在册成员时返回 `no_recipients`。其他成员超过 64 台时返回 `too_large`。

## 5. 接收规则

不论从直接连接还是信箱收到，一条 `SignedMsg` 按顺序过下面的检查，任何一步不过就丢弃：

1. 长度不超过上限（文字消息 1 MiB + 256 KiB 余量；其余 64 KiB）；能解码；`recipients` 合规（1–64、升序、无重复、不含作者）。
2. 签名对 `author` 有效。
3. `circle_id` 是本机当前的圈，且本机不在"加入中""离开中"。
4. `author` 是本机认定的在册成员，且不是本机。
5. 本机在 `recipients` 里。
6. **直接连接上**：`author` 必须是这条连接的对端。别的设备转来的消息一律不收。（信箱没有这一条：服务端报告的投递者不可信，靠签名和第 4 条。）
7. `(author, stamp)` 在本机的"已删除"记录里（第 8 节）→ 不保存，回"已收到"。
8. `(author, stamp)` 已经保存过：内容相同 → 回"已收到"；内容不同 → 忽略、记警告、回"拒收"。
9. 保存并生效：
   - `Text` / `File`：出现在时间线上，发 `timeline_changed`。文件按本机的自动下载设置决定是否立即下载。
   - `Retract`：按第 8 节处理。

回执见第 6 节。第 1–6 步不过时：直接连接上回"拒收"（作者据此停止重试，状态记为 `refused`）；信箱里的直接跳过并确认掉，不卡住后面的信封。

`recipients` 里出现本机不认识或已移除的设备不影响接收（各设备对成员名单的认识可以有先后）；它们只在提供文件时再按第 9 节判断。

## 6. 投递

### 6.1 状态

作者对每条自己发出的消息、每台接收设备各记一个状态：

| 状态 | 含义 | 界面用词（建议） |
|---|---|---|
| `waiting` | 还没交给任何人 | 等待对方上线 |
| `mailed` | 已存进对方的服务端信箱，对方还没确认 | 已发出 |
| `delivered` | 对方设备确认收到 | 已送达 |
| `fetched` | 仅文件：对方已完整拿到文件 | 已收到 |
| `expired` | 30 天一直没能发出（始终停在 `waiting`），不再重试 | 未送达 |
| `cancelled` | 对方不再是成员，或消息在送到前被本机删除 / 撤回 | 不显示，或"已取消" |
| `refused` | 对方明确拒收（不应出现，出现即有缺陷或对方不守规矩） | 发送失败 |

状态只前进不后退：`waiting → mailed → delivered → fetched`；`waiting` 可以变为 `expired`，`waiting` / `mailed` 可以变为 `cancelled` / `refused`。
已 `delivered` 的不会变成 `cancelled`。`mailed` 不会变成 `expired`：对方很可能已经从信箱里取走了，只是双方还没同时在线过，
不能显示成"未送达"；它一直保持"已发出"，直到某次直接连接上得到确认。

### 6.2 直接连接

沿用到每个成员的长期连接（握手、互认成员、重复连接的处理都不变）。握手和账本交换完成（双方都发出 `backlog_done`）之后：

- 作者把发给对端的、状态为 `waiting` / `mailed` 的消息按 `stamp` 顺序发过去（`Msgs` 帧，一帧可装多条，不超过帧上限）。
  连接保持期间新写的消息立即发。
- 对端每处理一条回一个回执（`MsgAcks` 帧，可合并）：`received`、`file_done`、`refused`。
  回执必须在消息落库之后发。重复收到的消息同样回执。
- 作者收到 `received` → `delivered`；`refused` → `refused`。没等到回执（连接断了）就保持原状，下次连接重发。连接内不设重发定时器。
- **文件完成的回报**：接收设备把一个文件完整下载并校验通过后（不论从谁那里下的），向作者发 `file_done`。作者当时不在线就记着
  （`files.done_told = 0`），下次与作者的连接建立后补发。作者收到后 → `fetched`。作者自己把文件完整发给了对方（上传以 `done` 结束）时
  直接记 `fetched`，不必等回报。这取代现在的 `handed` 表。

"只收不发"会话（新成员补取签发者日志）和被拒绝的连接上不传任何消息。

### 6.3 服务端信箱

沿用现有的待投递队列和服务端客户端，规则基本不变（`core-api.md` 第 9 节），只把"操作"换成"消息"：

- 条件：对方当时没有连接，且消息封装后不超过服务端给的信封上限（默认 16 KB）。约 300 毫秒后把发给同一台设备的多条合并成尽量少的信封。
- 服务端收下（201）→ `mailed`。之后对方连上来，作者照 6.2 重发仍未确认的消息，对方去重后回执 → `delivered`。
  所以"已送达"总是由对方设备亲自确认的；只走过信箱、双方还没同时在线过的消息停在"已发出"。
- 装不进信封的（超过约 16 KB 的文字）不走信箱，改为唤醒对方，等直接连接。
- `rate_limited`、`mailbox_full`、`forbidden` / `not_found`、`too_large`、网络错误的处理与现在相同。
- 账本操作（成员变更、设备信息）照旧也走信箱。
- 信封格式见 13.3。服务端接口、限额、`allow` 名单、推送都不改。

接收方读信箱：信封里的账本操作交给 `Store::ingest`（不变），消息按第 5 节处理。信箱里不回执。

### 6.4 过期与取消

- 发出 30 天（`Tuning::delivery_ttl`）仍是 `waiting` 的投递 → `expired`，出队。用户想再发就重新发送（是一条新消息）。
  这主要出现在没有服务端（仅局域网）、对方信箱一直满、或消息大到进不了信箱的时候。
- `mailed` 的投递不过期，每次与对方建立直接连接时照 6.2 重发求确认（消息很小，代价可以忽略）；但它对文件清理的保护只有 30 天（第 9 节）。
- 对方确定不再是成员（已知它被移除或退出、它的准入被作废，或本机换圈 / 开始离开）→ 它名下未送到的投递 → `cancelled`。
- 对方只是暂时"待定"（本机的账本还没同步到位，结论未定，见 `core-api.md` 11.3）→ **不取消**：这段时间不向它发送、不投信箱，
  投递保持 `waiting`，它恢复在册后照常送达；一直不恢复则按 30 天过期。
- 本机删除或撤回一条自己发出的消息 → 它还没送到的投递 → `cancelled`（见第 8 节）。

### 6.5 唤醒

不变：有装不进信封的消息要给离线设备时、本机开始下载文件而作者离线时，请求服务端唤醒对方（频率限制同现在）。

## 7. 发送规则

`send_text` / `send_files` / `send_files_moving`：

1. 本机在"加入中""离开中"→ `invalid_state`。
2. 展开接收名单：`SendTo::All` 见 4.3；`SendTo::Devices(列表)` 去重、去掉本机后必须非空（否则 `no_recipients`）、不超过 64 台、
   每一台都是本机认定的另一台在册成员（否则 `not_member`）。
3. 文件：与现在相同，先完整读一遍算 BLAKE3（`send_preparing` 事件），桌面端按原位置引用，手机端移进 `files/sent/`。
4. 在同一个数据库事务里写入消息和每台接收设备的 `waiting` 投递，然后发 `timeline_changed`，再交给 6.2 / 6.3。

作者只向自己认定的在册成员投递：一旦本机得知某台设备被移除，它名下的投递立即取消，之后的消息不会再把它写进名单。

## 8. 删除与撤回

### 8.1 两个动作

| 动作 | 接口 | 效果 |
|---|---|---|
| 只删这台设备上的 | `delete(item)` | 本机不再显示这条消息；正在进行的下载取消，`.fbpart` 和 FerryBeam 保管的这份文件删除（规则同现在的 `delete`）。记入本机的"已删除"记录。其他设备不受影响 |
| 从所有设备删除 | `delete_everywhere(item)` | 先在本机做一遍上面的事，再给这条消息的其他当事设备（仍在册的）发一条 `Retract` |

作者对自己发出的消息做任何一种删除时，它还没送到的投递一律取消（`cancelled`）：没送出去的不再送。
作者只删本机之后，已经收到的设备照常保留；本机不再能提供这个文件，其他接收设备之间仍可互相提供。

任何当事设备都可以"从所有设备删除"（与现在"任何成员可删任何条目"一致，只是范围缩小到这条消息的当事设备）。

### 8.2 `Retract` 的处理

`Retract` 是一条普通消息：有自己的 `stamp`、接收名单（目标消息的其他当事设备中本机认定仍在册的）、签名，走同样的投递、回执、信箱、过期规则。
它不出现在时间线上。

收到一条通过了第 5 节检查的 `Retract`（发出者记为 R，目标记为 T）：

- 本机持有 T：R 必须是 T 的当事设备，否则忽略。是 → 对 T 做一遍"只删这台设备上的"（本机若是 T 的作者，同样取消未送到的投递），发 `timeline_changed`。
- 本机不持有 T，但"已删除"记录里有 T：什么都不做。
- 本机不持有 T，也没有删除记录（撤回先到、消息后到）：保存这条 `Retract`。之后 T 到达并通过第 5 节 1–6 步时，
  若有保存着的、发出者是 T 当事设备的 `Retract` → T 不保存、记入"已删除"、回"已收到"。
  保存量：每个发出者最多 4096 条，保存 60 天，超出先丢最旧的。

### 8.3 "已删除"记录

表 `gone (author, stamp)`，本机删除或被撤回的消息各一行，**长期保留**（每行约 40 字节）。用途：重复送达（作者重发、信箱与直连各到一次、
服务端重放旧信封）不会让删掉的消息重新出现。随数据目录一起清除。

## 9. 文件

传输协议（`XferRequest` / `XferHeader` / 数据帧 / `XferTrailer`）、续传、整文件 BLAKE3 校验、中转策略、磁盘空间检查、内部存储位置、
隔离标记都不变。`XferRequest` 里的 `(author, seq)` 现在是消息的 `(author, stamp)`。变化只有两处：

**谁可以拿**（提供方的检查，对每条请求流）：

1. 请求方是本机认定的在册成员；
2. 本机持有这条消息（没删）；
3. 请求方在这条消息的接收名单里；
4. 本机是作者且源文件有效，或本机持有完整、校验过、未被改动的副本。

任何一条不满足都回 `NotFound`（不区分原因，不泄露这条消息是否存在）。第 3 条是新的：现在是真正的访问控制，由每个持有者各自执行。

**从谁那里拿**（接收方）：先找作者；作者不在线或回"来源不可用"时，依次找这条消息接收名单里其他在线的在册成员。
不再询问名单以外的设备。`WaitingPeer` 的含义相应变为"作者和其他接收设备都不在线"。

**来源都不在了**：作者确定不再是成员（被移除、退出、本机换了圈；只是暂时"待定"的不算，照常等待，见 6.4），
且接收名单里除本机外也没有在册或待定的成员时，这个文件再也拿不到。
还没下完的条目变为 `SourceUnavailable`，`error_code = not_member`（不是无限期的 `WaitingPeer`），正在进行的下载停下、`.fbpart` 保留；
`download()` 重试得到同样的结果。界面据此显示"这台设备已不在你的设备里，文件无法下载"。名单里还有别的在册成员时照常向它们要。

自动下载：收到的文件消息一律按本机的自动下载上限处理（现在凡是收到的都是发给本机的）。1a0c830 里"接收方不含本机就不自动下载"的逻辑和
`FileBody.recipients`、`send_files_to` / `send_files_moving_to` 一并删除。

清理规则（`design.md` 14.7）里"本机发出、还有成员没取走的不被规则清理删除"改为按投递状态判断：这条消息还有 `waiting` / `mailed` / `delivered`
状态、且写入不超过 30 天的投递时保留；全部 `fetched` / `expired` / `cancelled` / `refused` 或超过 30 天后可清理。

转发收到的文件（把 `files/` 下的文件再发给别的设备）照旧：是一条本机署名的新消息，引用同一个内部文件。

## 10. 存储

数据库布局版本加一（`SCHEMA_VERSION = 2`），不写升级代码。账本相关的表不变（`outbox` 保留，只给账本操作的信箱投递排队）。
`items`、`tombstones`、`handed` 由下面的表取代；
`files` 保留，主键含义改为消息的 `(author, stamp)`，加一列 `done_told`。表名和列由实现者定稿，这里给出必须记录的内容：

| 表 | 内容 |
|---|---|
| `msgs` | 每条持有的消息：`author, stamp, circle, kind, to_all, payload, sig, received_ms`，以及展开的显示字段（文字；文件的名字、大小、类型、批次、相对路径、哈希；撤回的目标） |
| `msg_rcpt` | `author, stamp, device`：接收名单展开，供按对话查询和提供文件时检查 |
| `deliveries` | 本机发出的消息：`stamp, recipient, state, updated_ms`；待发信箱队列由 `state in (waiting)` 加入队时间得出，或另设列 |
| `gone` | `author, stamp`：已删除记录（8.3） |
| `files` | 同现在，另加 `done_told`（6.2） |
| `names` | `device, name, platform`：见过的设备的名字。成员被移除、本机换圈后，旧消息仍能显示当时的设备名 |

`timeline` 按范围查询要有索引：按 `stamp` 全量；按"与某设备的对话"（`msg_rcpt.device` 或 `author`）；按 `to_all`。

## 11. 核心库接口

### 11.1 类型

```rust
pub enum SendTo { All, Devices(Vec<DeviceId>) }

pub enum Scope {            // 时间线的查询范围
    Everything,             // 本机持有的全部消息
    All,                    // to_all 的消息（"所有设备"对话）
    With(DeviceId),         // 不是 to_all、且该设备是当事设备的消息（与它的对话）
}

pub struct TimelineItem {
    pub id: ItemId,                 // (author, stamp)
    pub timestamp_ms: u64, pub hlc: u64,
    pub author_name: String,        // 在册成员取当前名字，否则取 names 里记下的
    pub is_mine: bool,
    pub to_all: bool,               // 新
    pub recipients: Vec<Recipient>, // 新：接收名单（含本机），带名字
    pub deliveries: Vec<Delivery>,  // 新：仅 is_mine，与 recipients 同序
    pub content: ItemContent,       // Text / File，同现在；FileItem.recipients 删除
}
pub struct Recipient { pub device: DeviceId, pub name: String, pub platform: Option<Platform>, pub is_self: bool }
pub struct Delivery  { pub device: DeviceId, pub state: DeliveryState, pub updated_ms: u64 }
pub enum DeliveryState { Waiting, Mailed, Delivered, Fetched, Expired, Cancelled, Refused }   // JSON：snake_case

pub struct Conversation {           // 给"对话列表"用
    pub scope: Scope,               // All 或 With(设备)
    pub name: String,               // 设备名；All 时为空，由界面给文案
    pub platform: Option<Platform>, // 设备平台（在册成员取当前值，否则取 names 里记下的）；All 时为 None
    pub is_member: bool,            // 该设备现在是否在册（All 恒为 true）
    pub last: Option<TimelineItem>, // 最近一条
}
```

### 11.2 方法（只列有变化的）

| 方法 | 说明 |
|---|---|
| `fn send_text(&self, text: &str, to: SendTo) -> Result<ItemId>` | 规则见第 7 节 |
| `async fn send_files(&self, paths, to: SendTo) -> Result<Vec<ItemId>>` | 同上；桌面端 |
| `async fn send_files_moving(&self, paths, to: SendTo) -> Result<Vec<ItemId>>` | 同上；手机端 |
| `fn timeline(&self, scope: Scope, before: Option<ItemId>, limit: usize) -> Result<Vec<TimelineItem>>` | 多一个范围参数；`Retract` 和不认识的消息不返回 |
| `fn item(&self, id: ItemId) -> Result<Option<TimelineItem>>` | 签名不变（应用按 `timeline_changed` 里的条目 ID 局部刷新时用它）；本机没有或已删除返回 `None` |
| `fn conversations(&self) -> Result<Vec<Conversation>>` | "所有设备"（有 `to_all` 消息或其他成员不少于两台时给出）加每台有过消息或现在在册的其他设备；按最近一条的时间倒序 |
| `fn delete(&self, item: ItemId) -> Result<()>` | 语义改为只删本机（8.1） |
| `fn delete_everywhere(&self, item: ItemId) -> Result<()>` | 新（8.1）。错误：`NotFound` |
| `async fn wait_delivered(&self, items: Vec<ItemId>, timeout: Duration) -> bool` | 新：等到这些消息的每个投递都不再是 `waiting`（即已送达或已进信箱）。命令行的一次性命令用它代替 `wait_synced` |
| `download` / `cancel` / `confirm_relay` / `export` / `mark_exported` / `delete_stored` / `cleanup` / `storage_usage` / `uploads` | 签名不变 |

删除：`send_files_to`、`send_files_moving_to`、`FileItem.recipients`。`ingest_envelope` 的返回值含义改为"信封里是否有新的账本操作或新消息"。

### 11.3 事件与错误码

- `timeline_changed { item }`：除现有时机外，投递状态变化时也发（带 `item`）。不新增事件类型。
- `upload_progress`、`transfer_progress`、`send_preparing`、`relay_confirm_needed`、`storage_warning`：不变。
- 新错误码 `no_recipients`（发送时没有可发的设备）。
- `mailbox_full` / `mailbox_forbidden` / `too_large` 事件的 `item` 现在是受影响的那条消息，`device` 填接收设备。
- `sync_stalled` 仍然存在，但只表示某成员的**账本**接不上，不再影响任何消息的显示。

### 11.4 现有代码的落点（给核心工程师）

| 位置 | 现状 | 改动 |
|---|---|---|
| `op.rs`、`proto.rs` | `OpBody` 六种；`FileBody.recipients` | 去掉三种内容操作；新增 `MsgPayload` / `SignedMsg` / `Parcel` / `Msgs` / `MsgAcks` |
| `store.rs` | `items`、`tombstones`、`outbox`、`handed`；`ingest` 产出时间线条目；`outbox` 只存 `(recipient, author, seq)`、内容靠 `op_at` 从日志读 | 第 10 节的表；消息的保存、查询、投递状态机单独成模块，不放进 `ingest` |
| `node.rs` `after_ingest` | 本机操作入信箱队列；收到的操作转发给其他已连接成员；新文件触发自动下载 | 账本操作照旧；消息**不转发**；自动下载移到消息的接收路径 |
| `node.rs` `ingest_envelope`、`deliver_offline` | 明文是 `SignedOp` / `OpBatch`，一律交给 `store.ingest` | 明文是 `Parcel`；账本操作与消息分别处理。自定义 `OfflineDelivery`（只给测试用）同样改为装 `Parcel` |
| `server_link.rs` `enqueue` / `prune` / `flush` / `acked` | 接收方是"所有离线成员"；出队看对端确认的日志长度 | 账本操作保持现状；消息按 `deliveries` 入队，出队看回执（6.2）、过期与取消（6.4）。`notify_once` 报错时的条目改为取消息 |
| `sync.rs` `run_session` / `writer_loop` | 握手、凭证、日志补发、实时转发 | `backlog_done` 之后加入消息的补发、实时发送与回执处理 |
| `xfer.rs` `serve_stream`（约 587–632、675 行） | 只检查请求方是在册成员；非作者在 `Done` 时也提供 | 加第 9 节第 2、3 条 |
| `xfer.rs` 下载循环（约 1668–1683 行） | 来源 = 作者 + 所有在线成员 | 来源 = 作者 + 接收名单里其他在线成员 |
| `storage.rs`（约 505–510 行） | "还有成员没取走"按所有其他成员判断 | 按投递状态判断（第 9 节） |
| `envelope.rs` | 版本 1、2 | 只留版本 3（13.3） |
| `types.rs` | `FileItem.recipients` | 11.1 的类型 |

## 12. 应用、命令行端、服务端

### 12.1 应用：结构

- **只有一台其他设备**：主界面直接是与它的对话，没有列表，没有任何"发给谁"的选择。查询范围用 `Scope::Everything`，
  发送用 `SendTo::Devices([它])`（以后加了第三台设备，这些消息仍归在与它的对话里）。
- **两台及以上其他设备**：主界面是对话列表——最上面固定"所有设备"，下面每台设备一行（名字、平台图标、在线状态、最近一条的摘要和时间）。
  点进去是对话。电脑宽屏下列表在左、对话在右。
- 在某台设备的对话里发出的消息只发给它（`SendTo::Devices([它])`）；在"所有设备"里发出的发给全部（`SendTo::All`）。
  界面不提供"选其中几台"，核心库和命令行端支持。
- 已移除的设备：若本机还留着与它的消息，它的对话排在列表末尾、置灰、只读。
- **对话页沿用现在的通栏卡片样式**（收到的实底、本机发出的描边；机主 2026-11-17 已确认不要左右气泡）、5 分钟归组、图片网格、
  长文字折叠。变的是外层结构（多了对话列表）和每条消息下方的状态，不是卡片本身。
- 设备详情页加一个"发消息"入口，进入与它的对话。

### 12.2 应用：细节

- 发出的消息下方显示状态：一对一对话里是一个词（等待对方上线 / 已发出 / 已送达 / 已收到）；"所有设备"里是"已送达 2/3"，点开看每台设备。
  传输中的文件沿用现在每台设备的进度显示（`upload_progress`）。
- 没有明确目标的入口——系统分享进来、拖到托盘图标或窗口、全局粘贴：只有一台其他设备时直接发给它；否则弹一个设备列表（含"所有设备"），
  默认选中上次用的那一个。
- 删除菜单两项："删除"（只删这台设备上的）和"从所有设备删除"，后者带确认。
- 离线期间发来的消息按发出时间排进对话；对话列表按最近一条排序，未读提示沿用并扩展现在的"N 条新消息"。
- 通知标题用发送设备的名字；点通知进入对应对话。
- 没有其他设备时：输入框不可用，引导"添加设备"。
- 文案里不出现"投递""信箱""接收名单"这类词。
- 看图时左右滑动的范围是当前对话里的图片，不再是全部图片。

### 12.3 应用：现有代码要动的地方

依据 2026-11-18 对 `app/` 的只读调查。

| 位置 | 现状 | 改动 |
|---|---|---|
| `lib/backend/backend.dart`（`FerryBeamBackend`） | `sendText(text)` 无接收方；`sendFiles(paths, {recipients})`；`timeline({before, limit})` 只有一条；`delete` 是全圈删除 | 按 11.2：发送带 `SendTo`，`timeline` 带范围，新增 `conversations()`、`deleteEverywhere()`，`delete` 改为只删本机 |
| `lib/backend/models.dart` | `TimelineItem` 只有 `id`、`timestamp`；`FileItem.recipients`；`TimelineChanged` 不带参数 | `TimelineItem` 加 `isMine`、`authorName`、`toAll`、`recipients`、`deliveries`；删 `FileItem.recipients`；`TimelineChanged` 带上条目 ID（桥接层本来就有，Dart 侧丢掉了） |
| `rust/src/api/node.rs`、`lib/backend/rust_mapping.dart`、`rust_backend.dart` | 调 `send_files_to` 等；映射时丢掉 `is_mine`、`author_name`、`TimelineChanged.item` | 跟随核心库新接口，重新生成绑定；不再丢这些字段 |
| `lib/backend/fake_backend.dart` | 一条全局 `_items`；`simulateIncomingFile(..., recipients)` 只决定是否自动下载 | 按点对点模型重写：每条消息有接收名单和投递状态；提供模拟"对方上线 / 送达 / 收到文件"的方法。全部组件测试依赖它，先改它 |
| `lib/state/app_controller.dart` | 一条全局 `items`，任何 `TimelineChanged` 都整页重读；`_sendTo` 只存内存、只管文件；`delivered` 只来自上传完成事件、重启即丢 | 改为"对话列表 + 当前打开的对话"两份状态，按事件里的条目 ID 局部刷新；删 `_sendTo`、`delivered`（由 `deliveries` 取代，`uploads` 仍用于实时进度）；新到消息的提示带上所属对话 |
| `lib/ui/shell.dart` | 导航是"时间线 / 设备 / 设置"；分享进来固定发给所有设备；通知标题取最后一条的作者 | 首页按 12.1；分享 / 拖放 / 粘贴走目标选择；通知按对话分别发，点开进入对应对话 |
| `lib/ui/timeline/timeline_page.dart` | 单一时间线加全局输入框 | 变成带范围参数的对话页；新增对话列表页；空状态与标题文案重写 |
| `lib/ui/timeline/entries.dart` | `_MeantFor`（"发给了 X"，前提是非接收方也看得到）；`_SendProgress` 读内存里的 `delivered` | 删 `_MeantFor`；发送状态改读 `deliveries`（持久）加 `uploads`（实时进度）；"所有设备"对话里收到的消息仍显示作者设备名 |
| `lib/ui/timeline/send_to.dart` | 多选，只管文件，"全选 = 空" | 改成单选的目标选择（某一台或"所有设备"），只用于分享、拖放、粘贴这类没有明确目标的入口 |
| `lib/ui/timeline/entry_actions.dart` | 删除 = 从所有设备删除 | 两项："删除"与"从所有设备删除" |
| `lib/ui/files/image_viewer.dart` | 在 `app.items` 的全部图片间滑动 | 限于当前对话 |
| `lib/ui/devices/device_detail.dart` | 只有状态、ID、改名 / 移除 | 加"发消息" |
| `lib/l10n/app_zh.arb`、`app_en.arb` | `composerHint`"发给你的所有设备"、`emptyBody`、`deleteBody`、`picturesDeleteBody`、`sendToHint` / `sendToLabel` / `sendToTitle` / `fileMeantFor`、`devicesFootnote`、`navTimeline` 等都在描述共用时间线 | 重写；新增各投递状态、两种删除、对话列表、目标选择的文案 |
| `lib/dev/test_hooks.dart`、`lib/launch_options.dart` | `--send-text` / `--send-file` / `--send-generated` 固定发给所有设备 | 默认仍发给所有设备（`SendTo::All`）；新增 `--send-to=<设备名或 ID>` 测定向发送；`received text from` / `download done` 等日志格式不变 |
| `test/app_test.dart` | `'timeline as a ledger'` 组断言"文字总是发给全部""非接收方也看到文件并可手动下载""Received by" | 这一组重写；`'timeline'`、`'entry menus'`、图片查看器、分享相关的测试跟着改 |
| `test/rust_backend_e2e_test.dart`、`rust_mapping_test.dart` | "删除在两端都生效"等 | 按新语义改 |

### 12.4 命令行端

依据同一天对 `crates/ferrybeam-cli` 的调查。命令行端面向懂技术的用户，保留完整能力（包括发给其中几台）。

| 命令 | 改动 |
|---|---|
| `text`、`send` | 新增 `--to <设备>…`（可重复，接受设备 ID、ID 前缀或名字）；不给 = 所有设备。JSON 里的 `synced` 改为 `delivered`（`wait_delivered` 的结果） |
| 一次性 `send` | 等待名单从"当时在线的所有成员"改为这批消息的接收名单；退出条件改为各投递到达 `fetched`（或空闲超时）。原来"对方从别的成员拿到文件时本机不知道"的已知限制随之消失 |
| `timeline` | 新增 `--with <设备>` / `--to-all`（对应 `Scope::With` / `Scope::All`），不给 = 全部 |
| `delete` | 语义改为只删本机；新增 `--everywhere` |
| `delete-local` | 改名 `delete-stored`（它对应核心库的 `delete_stored`，只删文件副本、保留消息），避免与"只删本机"混淆 |
| `item`、`download`、`cancel`、`confirm-relay`、`export` | 不变 |
| JSON 条目 | 新增 `to_all`、`recipients`、`deliveries`；`FileItem` 里的 `recipients` 删除 |
| 短 ID | 现在是 `<作者前缀>:<序号>`。序号换成 `stamp` 后是 18 位数字，短形式要重新设计（例如作者前缀加 `stamp` 末几位、有歧义时报错）。由命令行工程师定，写进 `docs/cli.md` |
| 本机通道 | `Command` 枚举跟着变，握手与格式不变 |

冒烟脚本（`smoke/smoke.py`）：现有 9 个场景里，1、9 不受影响；2–6、8 的判断（两边条目 ID 相同、接收方用发送方的 ID 查询）在新模型下仍然成立，
因为同一条消息在两端的 `ItemId` 相同；7（三台设备、移除后的内容不出现）改为用"所有设备"发送。新增场景：

- 只发给 B：C 上没有这条消息，C 对它 `download` 得到 `not_found`。
- 发给 B 和 C，B 下载完后 A 退出：C 从 B 拿到文件，哈希一致。
- B 离线时 A 发文字：A 上状态从 `waiting` / `mailed` 到 B 上线后的 `delivered`。
- `delete` 只影响本机；`delete --everywhere` 之后各当事设备都没有这条消息，包括当时离线、之后才上线的。

### 12.5 服务端

接口、鉴权、限额、表结构都不改。服务端把信封当作不透明字节，不受信封版本变化影响。

- `allow` 名单（接收方上报的"允许给我投递的设备"）仍是圈内其他在册成员，最多 64 项（`max_allow_entries`），与接收名单上限 64 一致：
  一个圈实际最多 65 台设备。
- 每台设备的信箱只按字节限额（默认 1 MiB），"发给所有设备"的文字在每台离线设备的信箱里各占一份——与现在每条操作对每个离线成员各投一份相同，
  服务端负载不变。
- `docs/server.md` 里把 `allow` 称作"圈的成员关系"的说法保留即可；另有两处与实际不符的旧描述（第 215 行说 `.env` 没有 `MAX_DEVICES` 时回退为不限，
  实际 compose 文件回退为 500；第 8、432 行说部署文件尚未编写）顺手改掉。

### 12.6 端到端脚本

`app/tool/` 下的脚本（`e2e_windows.ps1`、`e2e_cli_gui.ps1`、`e2e_windows_files.ps1`、`android_followup.ps1`、`e2e_mac_android.py`、`e2e_ios.py`）
都是两台设备互传，判断依据是日志里的 `received text from`、`download done … sha256=` 和命令行 `timeline` 的 JSON。这些在新模型下仍然成立；
要跟着改的是命令行 JSON 的字段名，以及按 `files/received/<作者>-<序号>/` 描述目录的注释（脚本本身按文件名递归查找，不受影响）。
`e2e_windows.ps1` 第 2 阶段"对方离线时发送"是否真的在对方离线时发出（测试钩子会先等到有设备在线），调查时没能确认，改脚本时一并查清。
三台设备的定向发送场景放在核心库集成测试和命令行冒烟里，不要求图形端的端到端脚本覆盖。

## 13. 线上协议

### 13.1 协议标识

三个 ALPN 都改为 `/2`（`ferrybeam/pair/2`、`ferrybeam/sync/2`、`ferrybeam/xfer/2`），旧版本的设备连不上而不是半通不通。

### 13.2 长期连接上的新帧

`SyncFrame` 新增两种（握手、`Certs`、`Ops`、`Have`、`Reject`、`Ping` / `Pong` 不变）：

```
Msgs    { repeated SignedMsg msgs }                         // 一帧不超过 8 MiB、1024 条
MsgAcks { repeated MsgAck { author(32), stamp, state } }    // state：received=1 / file_done=2 / refused=3
```

双方都发出 `backlog_done` 之前收到的 `Msgs` 按协议错误处理（关闭码 3）。

### 13.3 信封

只保留一种信封，版本字节 `0x03`，明文是
`Parcel { repeated SignedOp ops = 1; repeated SignedMsg msgs = 2 }`，密钥派生上下文 `"ferrybeam envelope v3 key"`，附加数据前缀
`"ferrybeam envelope v3"`，其余（一次性 X25519、ChaCha20-Poly1305、16 384 字节上限）不变。版本 1、2 删除。
信封里任何一项验签失败只丢弃那一项，不作废整个信封（账本操作和消息互不牵连）。

### 13.4 文件传输

`XferRequest.seq` 填消息的 `stamp`，其余不变。

## 14. 安全

### 14.1 性质（实现后要逐条有测试）

对每一台诚实设备：

1. 只保存签名有效、作者是本机认定的在册成员、接收名单里有本机、属于本机当前圈的消息。直接连接上还要求作者就是对端。
2. 只向自己认定的在册成员投递；得知某设备被移除后，不再向它投递，也不再接受它的消息。
3. 只把文件提供给接收名单里的在册成员；对其他任何请求的回答与"没有这条消息"相同。
4. 从任何来源拿到的文件都按作者签名的哈希校验（不变）。
5. 删除过的消息不会因为重发或重放再次出现。
6. 撤回只对目标消息的当事设备发出的有效；撤回不了别人之间的消息。
7. 被移除设备的私钥签出的消息、撤回、回执，对已得知移除的设备没有任何效果（没有连接、过不了第 5 节第 4 步）。
8. 一条消息在另一个圈里重放无效（`circle_id`）。

### 14.2 已知的边界（写进使用说明）

- **尚未得知移除的设备**在得知之前仍会把消息发给被移除的设备、接受它的消息、给它提供名单里有它的文件——与现在相同（`core-api.md` 13.7 第 4 条）。
- **仍在册的设备被攻破**不在防护之内：它能读到发给它的一切，能以自己的名义发消息、撤回它是当事设备的消息。它**不能**再读到没发给它的消息，这一点比现在强。
- 服务端能看到谁给谁投了多少个信封、多大，看不到内容（不变）。服务端重放旧信封不会产生重复或让删除的消息复活（14.1 第 5 条）。
- 每台接收设备都知道同一条消息还发给了谁。
- 一台设备被移除之前发出、之后才到达的消息不被接收（到达时作者已不是成员）。
- "已收到"（文件）的回报是尽力而为：接收设备把回报写上连接就记为已告知，连接恰好在这一刻断开时，发送方会停在"已送达"。
- 只经过信箱、双方还没同时在线过的消息，发送方看到的一直是"已发出"而不是"已送达"（信箱里不回执，以免每条消息多一次服务端往返）。
- 时钟明显超前的设备发出的消息会排在最后面，并把其他设备的时钟带快（现有行为，未改）。

### 14.3 交给独立审查者的要点

实现完成后由没参与实现的审查者（Opus 5.5）复验，并写复现程序尝试打破 14.1 的每一条。重点：

- 第 5 节每一步的顺序和缺省分支；信箱路径没有"作者即对端"这一条时还剩哪些保证。
- 文件提供方的检查（第 9 节）有没有旁路：续传偏移、并发流、消息被删除或撤回过程中的竞态、`recipients` 里混入非成员。
- 撤回先到 / 后到 / 重复 / 由非当事设备发出 / 目标作者自己已删除，各种顺序。
- 成员变化与投递的竞态：移除发生在消息入队之后、发出之前；换圈时的队列清理。
- 内容搬出账本后，规则集 Ω 原来靠 `learned` 给出的那条保证，是否确实由 14.1 第 2、3 条完整接替。
- 资源上限：`Msgs` 帧、保存的 `Retract`、`gone` 表、投递队列，被一台在册但不守规矩的设备灌满时的表现。
- 一并补上成员模型第四轮审查留下的缺口（`docs/status.md`"进行中"第 1 项）。

## 15. 老板确认过的产品决定

2026-11-18 全部按"决定"一栏确认。

| # | 事项 | 决定 |
|---|---|---|
| 1 | 新加入的设备看不到以前的消息；"发给所有设备"只发给当时已有的设备 | 接受（这是点对点的本意） |
| 2 | 删除分两个动作："删除"只删这台设备上的；"从所有设备删除"另列，带确认 | 按此做 |
| 3 | 界面改成"每台设备一个对话 +'所有设备'对话"；只有两台设备时直接进对话 | 按此做。如要先控制工作量，可先在现有时间线上加"发给谁"的选择，下一步再改对话 |
| 4 | 一直没能发出的消息 30 天后标为"未送达"，不再重试（已存进服务器信箱的不算，保持"已发出"） | 按此做 |
| 5 | 还没配对任何设备时不能发送（现在可以先发，配对后同步过去） | 接受 |
| 6 | 界面上不提供"选其中几台设备"，只有"某一台"或"所有设备" | 按此做，以后有需要再加 |

## 16. 实施顺序与分工

接口以本文第 11 节为准冻结后，核心库与应用界面可以并行（界面先对着 `FakeBackend` 开发）。

| 步骤 | 内容 | 负责 | 备注 |
|---|---|---|---|
| 1 | 核心库：账本去掉内容；消息的存储、发送、接收、投递与回执；信封；文件的访问检查与来源；删除与撤回；接口与事件；单元和集成测试 | 核心工程师（Opus 5.5） | 独立 `CARGO_TARGET_DIR` |
| 2 | 命令行端跟进：`--to`、时间线范围、JSON 字段、一次性命令等送达；冒烟脚本改写 | 命令行工程师（Opus 5.5） | 步骤 1 的接口可编译后开始 |
| 3 | 应用：`Backend` 接口与 `FakeBackend`、对话列表与对话页、投递状态、删除菜单、分享 / 拖放 / 粘贴的目标选择、通知；组件测试 | 应用工程师（Opus 5.5） | 可与步骤 1 并行 |
| 4 | 桥接层接上真实核心库，重新生成绑定 | 应用工程师 | 步骤 1、3 之后 |
| 5 | 独立安全审查与复现程序（14.3） | 审查者（Opus 5.5，未参与实现） | 发现的问题回到步骤 1 |
| 6 | 回归：四个 crate 测试、clippy、fmt、冒烟；Windows / macOS / Android / iOS 端到端脚本；真机 | 测试工程师，主管复跑 | 端到端脚本里"等条目出现""第三台设备也收到"之类的判断要改 |

实现期间各模块发现本文说不通或有遗漏的地方，报给主管改本文，不各自变通。

## 17. 文档跟进

实现完成并核对后：`docs/design.md` 第 4、5 节改写或标注"已被本文取代"；`docs/core-api.md` 第 4、5、6、7、9、10、11.3、13、14 节相应修改；
`docs/app.md`、`docs/cli.md`、`docs/status.md` 跟进；`docs/server.md` 接口部分不变，只改信封内容的说明和 12.5 提到的两处旧描述。
