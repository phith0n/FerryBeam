# FerryBeam 服务端说明（ferrybeam-api / ferrybeam-server / deploy）

本文是服务端模块的最终行为说明，对应 `docs/design.md` 第 7 节以及第 10、11 节里与服务端有关的部分。
规格没写到或有歧义的地方，取舍见第 8 节。文中凡是没有实际验证过的内容都标了"未验证"。

- `crates/ferrybeam-api`：接口类型、错误码、限额常量、签名与验签；`client` 特性下有带类型的异步客户端。不依赖 iroh。
- `crates/ferrybeam-server`：可执行文件 `ferrybeam-server`（axum + SQLite），同时是一个库（测试在进程内起服务）。
- `deploy/`：`ferrybeam-server` 与 `iroh-relay` 的示例配置。`Dockerfile`、`docker-compose.yml`、`deploy/README.md` 尚未编写（见第 12 节），编写依据见第 10 节。

## 1. 鉴权（规格 7.1）

除 `GET /healthz` 和 `POST /internal/relay-auth` 外，每个请求带四个请求头：

| 请求头 | 内容 | 服务端接受的格式 |
|---|---|---|
| `X-FB-Device` | 设备 Ed25519 公钥 | 恰好 64 个小写十六进制字符；大写会被拒绝 |
| `X-FB-Timestamp` | Unix 毫秒时间戳 | 十进制数字，无符号、无前导零 |
| `X-FB-Nonce` | 16 字节随机数 | 恰好 32 个小写十六进制字符 |
| `X-FB-Signature` | Ed25519 签名 | 128 个十六进制字符（大小写均可） |

签名输入串（UTF-8，字段之间一个 `\n`，末尾没有换行）：

```
FB1\n<METHOD>\n<路径含查询串>\n<Timestamp>\n<Nonce>\n<请求体 SHA-256 的小写十六进制>
```

- `METHOD`：HTTP 方法的 ASCII 大写。
- 路径含查询串：请求行里的请求目标原样，例如 `/v1/mailbox?limit=50`。双方都不做任何规范化，所以**反向代理不得改写路径**（不能加减前缀、不能重新编码）。客户端的服务端地址因此只能是"协议://主机[:端口]"，不能带路径。
- `Timestamp`、`Nonce`：请求头里的字符串原样。
- 空请求体的哈希是 `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`。
- 签名：标准 Ed25519（RFC 8032，无预哈希、无上下文），对上面这串字节签名。验签用 `verify_strict`（额外拒绝小阶公钥和非规范签名）。

服务端的检查顺序（便宜的在前）：

1. 按 IP 限速 → `429 rate_limited`
2. 四个请求头的格式、时间戳与服务器时间相差不超过 5 分钟（含边界）→ `401 unauthorized`
3. 请求体大小（投递信封按信封上限，其余按 64 KiB）→ `413 too_large`
4. 验签 → `401 unauthorized`
5. 按设备限速 → `429 rate_limited`
6. Nonce 查重：同一设备的同一 Nonce 只接受一次 → `401 unauthorized`（消息为 `nonce was already used`）

Nonce 记录在 SQLite 里，保留到"请求时间戳 + 窗口 + 1 秒"，所以**服务重启后重放仍然会被拒绝**。被第 1–5 步拒绝的请求不消耗 Nonce，同一个已签名请求在 429 之后可以原样重发。

**规格之外的扩展**：服务端在每个响应上加 `X-FB-Server-Time: <Unix 毫秒>`。客户端本地时钟偏差超过窗口时会收到 401，可据此校正（`ferrybeam-api` 的客户端自动做，见第 6 节）。

### 1.1 固定测试向量

私钥是 RFC 8032 §7.1 TEST 1 的密钥。这三组向量写死在 `crates/ferrybeam-api/src/auth.rs` 的测试里，并且用另一套独立实现（Python `cryptography` 44.0.2）算过，结果逐字节一致。

```
私钥（32 字节种子）  9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60
公钥 = X-FB-Device   d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a
"对方设备"（TEST 2 公钥）
                     3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c
```

**向量 1：带查询串的 GET，空请求体**

```
METHOD     GET
路径       /v1/mailbox?limit=50
Timestamp  1767225600000            （2026-01-01T00:00:00Z）
Nonce      000102030405060708090a0b0c0d0e0f
请求体     （空）
签名输入串（\n 表示换行符，实际只有一行一个字段）
  FB1\nGET\n/v1/mailbox?limit=50\n1767225600000\n000102030405060708090a0b0c0d0e0f\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
X-FB-Signature
  5185920828832b69f51d74b39dbe2bdf742bb5c66dcf1bcf2b2aefb3f5bf4a254f2a42ef045b9d03829c5722f78e558d9f0c3a349520a624132d2ceb50843703
```

**向量 2：POST 二进制请求体**

```
METHOD     POST
路径       /v1/mailbox/3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c
Timestamp  1767225600001
Nonce      ffffffffffffffffffffffffffffffff
请求体     ASCII 字符串 hello ferrybeam（15 字节）
请求体 SHA-256
  a661de90916e0e6f3ea67bd3a6e5e0aaa1e3f4d00dbb254802216430d75752ba
X-FB-Signature
  349a08ce637b63ed21256acd6de7e0212c41971db392bf8fa2b0b127b88268c295bde68f785446daed846a4ab11217962f22b4f3c3d075f2310656b9add9bb07
```

**向量 3：PUT JSON 请求体**

```
METHOD     PUT
路径       /v1/device
Timestamp  1767225600002
Nonce      a0a1a2a3a4a5a6a7a8a9aaabacadaeaf
请求体     {"platform":"cli","push":null,"allow":["3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"]}
请求体 SHA-256
  bbfc5f2f8421b0a374af11160f6f78f73e013dab7ceb5cb9eb7acb67b9b207a0
X-FB-Signature
  b189e0f5ea0ae5a2cf2affb9b569e14280d787abcffb589b3144c3c1e078fc8ff62959b99400e1780ab99a2aa4eee431e5ac86720775c14e6cc6d3f9e0735402
```

## 2. 接口（规格 7.2）

错误响应一律是 `{"error": {"code": "<机器可读>", "message": "<人可读>"}}`。`message` 不稳定，不要匹配它。
JSON 请求里不认识的字段会被忽略（向前兼容）。Base64 一律是标准字母表、带 `=` 填充。

| 方法与路径 | 成功 | 说明 |
|---|---|---|
| `GET /healthz` | `200 {"status":"ok"}` | 无需鉴权；数据库不可用时 `503 {"status":"unavailable"}` |
| `PUT /v1/device` | `200 {"created": bool, "limits": {…}}` | 见 2.1 |
| `DELETE /v1/device` | `204` | 删除登记、`allow` 名单和信箱；未登记时也返回 204 |
| `POST /v1/mailbox/{recipient}` | `201 {"id": N}` | 请求体是原始字节；见 2.2 |
| `GET /v1/mailbox?limit=N` | `200 {"messages":[…], "more": bool}` | 见 2.3 |
| `POST /v1/mailbox/ack` | `200 {"deleted": N}` | JSON `{"up_to_id": N}`；见 2.3 |
| `POST /v1/wake/{recipient}` | `202 {"queued": bool}` | 见 2.4 |
| `POST /internal/relay-auth` | `200`，正文 `true` 或 `false` | 见第 4 节 |

错误码与状态：

| code | 状态 | 何时出现 |
|---|---|---|
| `unauthorized` | 401 | 鉴权失败（第 1 节）；中转回调的 Bearer 令牌不对 |
| `forbidden` | 403 | 发送方不在接收方的 `allow` 里；`PUT /v1/device` 时服务端已达 `max_devices` |
| `not_found` | 404 | 接收方未登记；读信箱 / 确认时调用方自己未登记；路径不存在 |
| `too_large` | 413 | 信封超过上限；其他请求体超过 64 KiB |
| `mailbox_full` | 409 | 存入后接收方信箱会超过上限 |
| `rate_limited` | 429 | 按 IP、按设备或唤醒限速；带 `Retry-After: <秒>` |
| `bad_request` | 400 | **规格之外**：JSON 不合法、接收方 ID 格式不对、字段取值不合法、空信封。方法不支持时状态是 405、请求超时（30 秒）是 408，code 也是它 |
| `internal` | 500 | **规格之外**：服务端故障 |

### 2.1 `PUT /v1/device`

请求体：`{"platform": "<字符串>", "push": {"provider": "fcm", "token": "<令牌>"} | {"provider": "apns" | "apns-sandbox", "token": "<十六进制>", "topic": "<Bundle ID>"} | null, "allow": ["<公钥>", …]}`。

- **整体替换**：每次都要带完整状态。`push: null`（或省略）会清掉已存的推送令牌，`allow` 整体替换旧名单。
- `platform`：服务端只存不解释，接受 1–32 个 `a-z 0-9 _ -` 字符（规格列的六个值都满足；将来新增平台不需要升级服务端）。
- `push.provider` 接受 `fcm`、`apns`（正式环境）、`apns-sandbox`（开发环境：用开发描述文件签名的包）；`push.token` 为 1–4096 字节且不含空白字符。APNs 的令牌必须是十六进制（它会出现在发往 Apple 的请求路径里），并且必须带 `topic`（应用的 Bundle ID，1–255 个字母、数字、`.`、`-`）；FCM 的 `topic` 被忽略。（2026-11-20 加入 APNs，线上格式新增两个 provider 取值和 `topic` 字段。）
- `allow` 去重后最多 64 项（可配置），把自己写进去会被忽略、不占名额。
- 响应里的 `limits` 是服务端实际生效的限额：`max_envelope_bytes`、`max_mailbox_bytes`、`mailbox_ttl_secs`、`max_allow_entries`。

### 2.2 `POST /v1/mailbox/{recipient}`

- `recipient` 必须是 64 位小写十六进制，否则 `400 bad_request`。
- 检查顺序：接收方未登记 → 404；发送方不在接收方 `allow` 里 → 403；信箱放不下 → 409。发送方自己不需要登记，但必须在对方的 `allow` 里。设备不能默认给自己投递。
- 信封是不透明字节：服务端只存储、计数、转成 Base64 返回，不解析、不记日志。空信封 → 400。
- 上限按字节算：单信封 16384 字节，信箱 1048576 字节（等于上限允许，多一字节拒绝）。已过期的信封不占额度。
- 接收方有推送令牌时，存入后排队发一条 `mail` 推送（第 3 节）。推送失败不影响本次请求。

### 2.3 读信箱与确认

- `GET /v1/mailbox`：按 `id` 升序返回 `{id, sender, received_at_ms, payload_b64}`。`limit` 省略时为 100，超过 500 按 500 处理；`limit=0`、负数、非数字 → 400。`more` 表示这一页之后还有没有。
- 读取不删除。`POST /v1/mailbox/ack {"up_to_id": N}` 删除自己信箱里 `id <= N` 的信封，幂等；`N` 大于现有最大 id 也可以。
- `id` 是全局单调递增的整数，永不复用（SQLite `AUTOINCREMENT`）。
- 信封存入满 7 天即过期：读取时立刻不再返回，后台任务每 10 分钟物理删除一次（两个时间都可配置）。
- 调用方未登记时这两个接口返回 404，核心库可据此判断"需要重新登记"（比如服务端数据库丢失之后）。

### 2.4 `POST /v1/wake/{recipient}`

404 / 403 的判断与投递相同。不存任何东西。`queued` 为真表示接收方有推送令牌、服务端配置了该令牌所属的推送服务（FCM 或 APNs）且推送已入队；为假表示没东西可唤醒（仍然是 202）。唤醒另有一个更严的按发送设备限速（默认每分钟 6 次）。

## 3. 推送（规格 7.3）

- 发送器是一个接口（`push::PushSender`）。按令牌所属的服务分派：配置了 `push.fcm.service_account_file` 时 FCM 令牌走 FCM，配置了 `push.apns.key_file` 时 APNs 令牌走 APNs（3.1 节）；没配置的服务用空实现，其余功能照常。
- 推送在后台队列里发送（默认队列 1024、并发 16），请求处理从不等待 FCM；队列满时丢弃推送并记警告（信封仍在信箱里）。
- FCM HTTP v1 流程：服务账号 JSON → RS256 签名的 JWT（`iss`=`client_email`，`scope`=`https://www.googleapis.com/auth/firebase.messaging`，`aud`=`token_uri`，有效期 3600 秒）→ `POST token_uri` 换访问令牌（缓存到过期前 2 分钟，并发时只换一次）→ `POST {api_base}/v1/projects/{project_id}/messages:send`。
- 消息体（数据消息，值全是字符串）：

  ```json
  {"message": {"token": "<令牌>",
               "data": {"t": "mail" | "wake", "from": "<发送方公钥>", "p": "<信封 Base64>"},
               "android": {"priority": "HIGH", "ttl": "86400s"}}}
  ```

  `p` 只在 `mail` 且 Base64 文本不超过 3000 字符（即信封不超过 2250 字节）时出现。`ttl`：`mail` 默认 86400 秒，`wake` 默认 300 秒（规格没规定，可配置）。
- 错误处理：429 / 5xx / 网络错误最多试 3 次；401 丢弃缓存的访问令牌后重试；**只有** FCM 明确返回错误码 `UNREGISTERED` 或 `SENDER_ID_MISMATCH` 时才清除该设备的推送令牌（并且只在数据库里还是同一个令牌时清除）。不带错误码的 404、`INVALID_ARGUMENT`、凭证错误都不清令牌——以免我们自己配错项目时把所有用户的令牌清光。
- **未对真实 FCM 验证**。上面的流程只对着测试里的模拟 Google 服务端跑过（模拟端会用公钥校验 JWT 签名、检查各声明和请求格式）。真实环境里 `android.priority` 的取值写法、错误响应里 `details[].errorCode` 的实际形状，都要等有真实凭证后确认。

### 3.1 APNs（iPhone，2026-11-20）

代码在 `crates/ferrybeam-server/src/push/apns.rs`，测试 `tests/apns.rs`（模拟 Apple 的 HTTP/2 服务端，会校验 JWT 签名和各请求头）。

- **鉴权**：基于令牌。`.p8` 密钥（PKCS#8 的 P-256 私钥）签 ES256 JWT：头 `{"alg":"ES256","kid":<Key ID>}`，声明 `{"iss":<Team ID>,"iat":<当前秒>}`。
  同一个 JWT 用 50 分钟（Apple 接受一小时内的，且不许 20 分钟内换新）；收到 `403 ExpiredProviderToken` 时立刻换新并重试。
- **请求**：只用 HTTP/2（TLS 里协商 `h2`）。`POST {主机}/3/device/<设备令牌>`，请求头 `authorization: bearer <JWT>`、`apns-topic: <Bundle ID>`、
  `apns-push-type`、`apns-priority`、`apns-expiration`（当前时间 + TTL 秒）。
  主机按设备登记的 provider 选：`apns` → `https://api.push.apple.com`，`apns-sandbox` → `https://api.sandbox.push.apple.com`。
  `topic` 是设备登记时带上的自己的 Bundle ID，必须在 `push.apns.bundle_ids` 里（默认 `app.ferrybeam`、`app.ferrybeam.dev`），否则不发。
- **两种消息**：

  ```json
  mail（apns-push-type: alert，priority 10，TTL 默认 86400 秒）：
  {"aps": {"alert": {"loc-key": "notify.hidden"}, "mutable-content": 1, "category": "app.ferrybeam.item"},
   "t": "mail", "from": "<发送方公钥>", "p": "<信封 Base64>"}

  wake（apns-push-type: background，priority 5，TTL 默认 300 秒）：
  {"aps": {"content-available": 1}, "t": "wake", "from": "<发送方公钥>"}
  ```

  `t` / `from` / `p` 与 FCM 的 data 相同（`p` 的规则也相同，最大的内嵌信封连同其余字段约 3.2 KB，低于 APNs 的 4 KB 上限；万一超过就去掉 `p`）。
  `mail` 的提示文字只是应用里的一个字符串键（"收到新内容" / "New item"），真正显示什么由应用的通知服务扩展决定：它用内嵌的信封解密出
  "发送设备名：文字开头"，做不到时保留这句通用文字（见 `docs/ios.md` 第 4 步）。
- **错误处理**：`410`（Unregistered）和 `400 BadDeviceToken` 清除该设备的令牌（同样只在数据库里还是同一个令牌时）；
  `400 DeviceTokenNotForTopic` 等其他 4xx、`403 InvalidProviderToken` 不清令牌（可能是我们自己配错了）；`429`、`5xx`、网络错误最多试 3 次。
- **存储**：不改表结构。`devices.push_provider` 列对 APNs 存 `apns:<topic>` 或 `apns-sandbox:<topic>`，FCM 仍存 `fcm`。
- **未对真实 APNs 验证**（还没有 `.p8` 密钥）。

**机主要做的事（拿到推送之前必须）**：

1. 登录 developer.apple.com → Certificates, Identifiers & Profiles → **Keys** → "+"。名字随意（如 "FerryBeam APNs"），勾选
   **Apple Push Notifications service (APNs)**，环境选 **Sandbox & Production**，Continue → Register。
2. 页面上记下 **Key ID**（10 个字符），点 Download 下载 `AuthKey_<Key ID>.p8`。**只能下载一次**，丢了只能作废重建；
   不要放进仓库（`.gitignore` 已忽略 `AuthKey_*.p8`），离线备份一份。
3. 部署时（用 `deploy/` 的 compose）：把文件放到服务器的 `deploy/secrets/`（`chmod 644`），`.env` 加
   `APNS_KEY_FILE=/secrets/AuthKey_<Key ID>.p8` 和 `APNS_KEY_ID=<Key ID>`，`docker compose up -d server`。
   不用 compose 时对应的配置键是 `push.apns.key_file`、`push.apns.key_id`（环境变量 `FERRYBEAM__PUSH__APNS__KEY_FILE`、`…__KEY_ID`）；
   `team_id` 默认就是 365SB2575S。
4. 启动日志里 `push sender ready push=apns`（同时配了 FCM 是 `fcm+apns`）表示已生效。`--check` 会打印配置。

## 4. 中转回调 `POST /internal/relay-auth`

已对照 `iroh-relay` 1.4.1 源码（`src/main.rs` 的 `http_access_check_inner`）并用官方源码编译出的 `iroh-relay` 1.4.1 实际跑通：

- 中转对每个连接发一个**无正文的 POST** 到 `access.http.url`。
- 请求头 `X-Iroh-Endpoint-Id`，同时还带一个已弃用的同值请求头 `X-Iroh-NodeId`。值是 `EndpointId` 的 `Display`，即 **64 位小写十六进制**（`iroh-base` 的 `key.rs`：`HEXLOWER`），与规格的文本表示一致，不需要转换。
- 配了令牌时带 `Authorization: Bearer <令牌>`。
- 只有"状态 200 且正文恰好是 `true`"才放行；其他任何情况（包括请求失败）都拒绝。回调是每次连接时做一次，中转不缓存结果。

本服务端的行为：Bearer 令牌不对或缺失 → `401`；`relay.auth_token` 未配置时一律 401（中转因此谁也不放行）；令牌正确时返回 `200`，正文 `true`（设备已登记）或 `false`（未登记、请求头缺失或格式不对）。优先读新请求头，没有时读旧的。该路径不受按 IP 限速。配置了 `server.internal_listen` 时，这个路径**只**在内部监听上提供。

实测记录（本机，中转 `--dev` 明文模式，回调指向 `http://127.0.0.1:18081/internal/relay-auth`）：

```
未登记的密钥连接中转   → RESULT: REFUSED (The relay denied our authentication (not authorized))
  中转日志: HTTP access check failed: Deny access (reason: Invalid response text (must be 'true'))
  服务端日志: relay access check endpoint=7b28e9857f registered=false / POST /internal/relay-auth status=200
PUT /v1/device 登记后   → RESULT: ADMITTED
  中转日志: HTTP access check OK: Allow access
DELETE /v1/device 之后  → RESULT: REFUSED（同上）
```

由此带来的约束（请核心负责人注意）：**设备必须先 `PUT /v1/device` 登记成功，再去连中转**；`ferrybeam-server` 不可达时中转拒绝所有新连接；已经连上的连接在设备注销后不会被踢掉，下次重连才会被拒。

## 5. 限额与限速

| 项目 | 默认值 | 配置键 |
|---|---|---|
| 单信封 | 16384 字节 | `limits.max_envelope_bytes` |
| 每设备信箱 | 1048576 字节 | `limits.max_mailbox_bytes` |
| 信封过期 | 7 天 | `limits.mailbox_ttl_secs` |
| 清理周期 | 600 秒 | `limits.cleanup_interval_secs` |
| `allow` 名单 | 64 项 | `limits.max_allow_entries` |
| 设备总数 | 不限（**上线前务必设置**，见下方提醒） | `limits.max_devices` |
| 不活跃设备自动注销 | 180 天 | `limits.device_inactive_days`（0 = 不注销） |
| 按 IP 限速 | 每分钟 600，突发 300 | `rate_limit.ip_per_minute` / `ip_burst` |
| 按设备限速 | 每分钟 300，突发 150 | `rate_limit.device_per_minute` / `device_burst` |
| 唤醒限速（按发送设备） | 每分钟 6，突发 6 | `rate_limit.wake_per_minute` / `wake_burst` |

> **上线前务必设置 `limits.max_devices`。** 默认值 0 表示不限：服务端没有账号体系，任何人按公开协议生成一把密钥就能登记设备，登记成功即可使用中转（见第 11 节第 1 条）。按实际服务的人数估一个上限（每人的每台设备各算一个）。
> 用 `deploy/` 下的 docker compose 部署时，这个值来自 `deploy/.env` 里的 `MAX_DEVICES`（`.env.example` 写的是 500，即照着样例复制就是 500）；`.env` 里**没有**这一行时，compose 的回退值同样是 0（不限）。直接用 `ferrybeam-server.example.toml` 部署时，文件里的 `max_devices = 0` 是默认值，需要自己改。

限速是内存里的令牌桶（重启清零）。IPv6 按 /64 计。`*_per_minute = 0` 关闭该项。
按 IP 限速只作用于 `/v1/*`，在验签之前执行。

反向代理后的真实 IP：`server.trusted_proxy_header`（如 `X-Forwarded-For`）加 `server.trusted_proxies`（代理的地址或 CIDR）。只有 TCP 对端在可信名单里时才看这个头；从右往左取第一个不在可信名单里的地址，客户端自己伪造在左边的内容不起作用。配了头但没配可信名单时拒绝启动。

"活跃"的定义：通过鉴权的请求，或中转回调查到该设备（即设备连过中转）。

## 6. `ferrybeam-api` 客户端用法摘要

```toml
ferrybeam-api = { path = "../ferrybeam-api", features = ["client"] }
```

```rust
use ferrybeam_api::auth::{DeviceKey, RequestSigner};
use ferrybeam_api::client::{Client, ClientError};
use ferrybeam_api::types::{DeviceId, Platform, PushRegistration, RegisterDeviceRequest};
use ferrybeam_api::ErrorCode;

// 方式一：直接给 32 字节私钥种子（与 iroh SecretKey::to_bytes() 相同）
let client = Client::new("https://api.example.com", DeviceKey::from_secret_bytes(&seed))?;

// 方式二：不交出私钥，给 iroh 的 SecretKey 包一层
struct IrohSigner(iroh::SecretKey);
impl RequestSigner for IrohSigner {
    fn device_id(&self) -> DeviceId { DeviceId::from_bytes(*self.0.public().as_bytes()) }
    fn sign(&self, message: &[u8]) -> [u8; 64] { self.0.sign(message).to_bytes() }
}
```

（方式二里 iroh 那几个方法名是照 `iroh-base` 1.4.1 源码写的，但这段代码本身没有编译过，因为本 crate 不依赖 iroh。）

| 方法 | 对应接口 | 返回 |
|---|---|---|
| `Client::new(base_url, signer)` / `Client::builder(..)` | — | `timeout`（默认 15 秒）、`connect_timeout`（8 秒）、`http_client(reqwest::Client)`、`auto_clock_sync(bool)` |
| `health()` | `GET /healthz` | `()` |
| `register_device(&RegisterDeviceRequest)` | `PUT /v1/device` | `RegisterDeviceResponse { created, limits }` |
| `delete_device()` | `DELETE /v1/device` | `()` |
| `post_envelope(recipient: DeviceId, envelope: impl Into<Bytes>)` | `POST /v1/mailbox/{recipient}` | `u64`（信封 id） |
| `fetch_mailbox(limit: Option<u32>)` | `GET /v1/mailbox` | `MailboxPage { messages, more }`；`MailboxMessage::payload()` 解出字节 |
| `ack_mailbox(up_to_id: u64)` | `POST /v1/mailbox/ack` | `AckResponse { deleted }` |
| `wake(recipient: DeviceId)` | `POST /v1/wake/{recipient}` | `WakeResponse { queued }` |
| `device_id()`、`base_url()`、`clock_offset_ms()` | — | |

- `Client` 可以廉价克隆，可跨线程共享。每次调用是一次带超时的 HTTP 请求，**没有隐藏的重试**，唯一例外是时钟校正后重发一次。
- 错误类型 `ClientError`：`Api { status, code, message, retry_after }`、`Transport(reqwest::Error)`、`InvalidBaseUrl`、`UnexpectedResponse`。常用判断：`err.code() == Some(ErrorCode::NotFound)`、`err.retry_after()`、`err.is_retryable()`（网络错误、`rate_limited`、5xx 为真）。响应不是本服务端的错误格式时（比如反向代理的错误页）`code` 是 `ErrorCode::Unknown`。
- TLS 是 rustls + ring + 内置的 Mozilla 根证书（`webpki-roots`），不依赖进程级的 rustls 默认提供者，也不需要 Android 的平台证书集成。自签证书或私有 CA 请自己构造 `reqwest::Client` 传给 `http_client(..)`。不跟随重定向。
- 推送载荷类型 `types::PushPayload { t, from, p }`：应用把 FCM 的 `data` 映射转成 JSON 后可以直接用它反序列化，`envelope()` 解出内嵌信封。
- 两个可运行的例子：`crates/ferrybeam-api/examples/walkthrough.rs`（走一遍全部接口和错误）、`examples/register.rs`（登记 / 注销一台设备）。

给核心库的几点建议：

1. 启动时、推送令牌变化时、圈成员变化时都调 `register_device`，每次带完整状态。
2. 先登记，再连中转（第 4 节）。
3. 遇到 `rate_limited` 按 `retry_after` 等待后重试；一次要投很多小操作时尽量合并进一个信封（上限 16 KB），而不是每个操作一个请求。
4. 读信箱的循环：取一页 → 处理并落盘 → `ack_mailbox(最后一个 id)` → `more` 为真就继续。
5. `mailbox_full`、`forbidden`、`not_found`、`too_large` 原样重试没有意义。

## 7. 配置

`ferrybeam-server [--config <文件>] [--check] [--healthcheck [URL]]`

- 配置来源：内置默认值 → TOML 文件（`--config` 或环境变量 `FERRYBEAM_CONFIG`）→ 环境变量覆盖。不认识的键是错误，启动即失败。
- 环境变量覆盖：`FERRYBEAM__<段>__<键>`，全大写，段之间两个下划线，例如 `FERRYBEAM__SERVER__LISTEN=0.0.0.0:8080`、`FERRYBEAM__RELAY__AUTH_TOKEN=…`、`FERRYBEAM__PUSH__FCM__SERVICE_ACCOUNT_FILE=/secrets/fcm.json`、`FERRYBEAM__SERVER__TRUSTED_PROXIES=["10.0.0.0/8"]`。
- `--check`：加载并校验配置，打印结果（秘密已遮盖）后退出。
- `--healthcheck [URL]`：探测 `/healthz`，健康退出码 0，否则 1；不给 URL 时探测配置里的监听地址。
- 日志写到标准错误；`RUST_LOG` 优先于 `log.level`。

全部配置键及注释见 `crates/ferrybeam-server/src/config.rs`（有测试保证这个文件能被加载，且文件里声称是默认值的地方确实等于默认值）。按段汇总：

| 段 | 键 |
|---|---|
| `[server]` | `listen`（默认 `127.0.0.1:8080`）、`internal_listen`（可选）、`database`（默认 `ferrybeam.sqlite`，`:memory:` 为内存库，父目录会自动创建）、`trusted_proxy_header`、`trusted_proxies`、`shutdown_grace_secs`（10） |
| `[auth]` | `timestamp_window_secs`（300） |
| `[limits]` | 见第 5 节，另有 `mailbox_page_default`（100）、`mailbox_page_max`（500） |
| `[rate_limit]` | 见第 5 节 |
| `[relay]` | `auth_token`（空 = 回调一律拒绝） |
| `[push]` | `queue_size`（1024）、`concurrency`（16） |
| `[push.fcm]` | `service_account_file`（空 = 不推送）、`api_base`、`timeout_secs`（10）、`mail_ttl_secs`（86400）、`wake_ttl_secs`（300） |
| `[push.apns]` | `key_file`（空 = 不发 APNs）、`key_id`、`team_id`（`365SB2575S`）、`bundle_ids`（`["app.ferrybeam", "app.ferrybeam.dev"]`）、`production_base`、`sandbox_base`、`timeout_secs`（10）、`mail_ttl_secs`（86400）、`wake_ttl_secs`（300） |
| `[log]` | `level`（`info`）、`format`（`text` 或 `json`） |

存储是单个 SQLite 文件（WAL 模式，会有 `-wal`、`-shm` 两个伴随文件）。四张表：`devices`、`allow`、`mailbox`、`nonces`。

日志内容：访问日志只有方法、路径、状态、耗时、客户端 IP 和设备公钥前 10 位；从不记录请求头和请求体。推送令牌只显示前 6 个字符加长度。
info 级别另有（2026-11-20）：`envelope stored recipient=… sender=… id=… bytes=… push=queued|dropped|no_token`、
`wake requested recipient=… sender=… has_token=… queued=…`，每条推送一行：`push accepted by the push service recipient=… kind=mail|wake provider=fcm|apns|apns-sandbox`、
`push not sent: no credentials for this push service …`、`push token invalid, cleared …`（附令牌前 6 位和服务给的原因），失败是 warn `push failed … error=…`。有一条测试把日志级别开到 TRACE，走一遍正常和失败路径，断言日志里没有信封内容（原文、Base64、十六进制）、没有完整推送令牌、没有中转令牌。

## 8. 与规格的偏离和歧义取舍

规格没有规定、由我补充的（都不改变规格已规定的行为）：

1. 新增错误码 `bad_request`（400，另用于 405 / 408）和 `internal`（500）。规格的六个错误码覆盖不了格式错误和服务端故障。
2. 新增响应头 `X-FB-Server-Time`，用于客户端校正时钟。
3. 规格没定义响应体的四处：`PUT /v1/device` 返回 `{created, limits}`；`POST /v1/mailbox/ack` 返回 `{deleted}`；`POST /v1/wake/…` 返回 `{queued}`；`DELETE /v1/device` 返回 204 无正文。
4. `forbidden` 多了一个用途：达到 `max_devices` 时拒绝新设备登记。
5. `not_found` 多了两个用途：读信箱 / 确认时调用方自己未登记；路径不存在。
6. 新增配置项 `max_devices`、`device_inactive_days`（默认 180 天自动注销不活跃设备）、`max_allow_entries`、唤醒单独限速、`internal_listen`。其中**默认开启且会改变行为的只有"180 天不活跃自动注销"**，不想要可设为 0。

对歧义的取舍：

1. "路径含查询串"取请求行原样，不规范化。
2. 请求头的大小写：设备公钥和 Nonce 必须小写（一个公钥只有一种文本形式）；签名十六进制大小写都收。
3. 时间戳窗口含边界（恰好相差 5 分钟算通过）。
4. `PUT /v1/device` 是整体替换，不是合并。
5. 发送方不需要自己先登记，只要在接收方的 `allow` 里。
6. `mailbox_full` 的判断是"存入后总字节数超过上限"；只算信封字节，不算元数据。
7. Base64 用标准字母表带填充；"不超过 3000 字符时内嵌"按 Base64 文本长度算。
8. `platform` 不限于规格列的六个值（服务端不解释它）。
9. 未登记的调用方读信箱返回 404，而不是空列表。
10. 时间戳超窗、Nonce 重放、签名错误都返回 `unauthorized`，靠 `message` 区分。

实现细节上值得知道的：超大请求在返回 413 之前会读掉并丢弃最多 256 KiB 的请求体，否则很多 HTTP/1.1 客户端只会看到连接被重置而看不到 413。

## 9. 核实过的 `iroh-relay` 配置键及依据

版本：`iroh-relay` 1.4.1（crates.io 当前最新，2026-10-21 发布）。依据是 crates.io 上该版本的源码 `src/main.rs`（`Config`、`TlsConfig`、`Limits`、`PerClientRateLimitConfig`、`RateLimitConfig`、`AccessConfig`、`HttpAccessConfig` 这几个结构体）和它的 README。

| 键 | 含义 | 依据与验证程度 |
|---|---|---|
| `[limits.client.rx]` `bytes_per_second` | 每个连接上，客户端发给中转的数据的持续速率，类型 u32，必须非零 | 源码；**已实测**：用真实二进制加载后，调试输出里 `client_rx.bytes_per_second: 131072` |
| `[limits.client.rx]` `max_burst_bytes` | 令牌桶容量；不设时是 `bytes_per_second / 10`；只设它不设速率会启动失败 | 源码（`server/streams.rs`）；**已实测**加载出 `262144` |
| `access.http.url` | 访问控制回调地址 | 源码与 README；**已实测**（第 4 节） |
| `access.http.bearer_token` | 回调用的 Bearer 令牌；环境变量 `IROH_RELAY_HTTP_BEARER_TOKEN` 存在时以环境变量为准 | 源码；**已实测**（用的是环境变量） |
| `http_bind_addr`、`enable_quic_addr_discovery`、`enable_metrics`、`metrics_bind_addr` | 见 `deploy/relay/iroh-relay.toml.template` 里的注释 | 源码；用真实二进制解析通过 |
| `[tls]` `https_bind_addr`、`quic_bind_addr`、`cert_mode`、`hostname`、`contact`、`prod_tls`、`cert_dir` | TLS 与证书 | 源码；用真实二进制解析通过。**Let's Encrypt 签发、HTTPS、QUIC 的实际运行未验证** |

限速只有接收方向（`rx`，客户端 → 中转），上游没有发送方向的配置；`limits.accept_conn_limit` / `accept_conn_burst` 在 1.4.1 里是"尚未实现、设置无效"（源码注释）。桶可以透支，所以大于桶容量的帧不会卡死，只是之后要等更久。

其他从源码里看到、部署时容易踩的：

- 命令行参数是 `--config-path <文件>`（短参数 `-c`），**不是** `--config`。上游 `docker/README.md` 里写的 `--config` 与 1.4.1 的实际参数不符（以 `iroh-relay --help` 为准）。
- `--config-path` 指向的文件**不存在**时，中转不报错，直接用内置默认值启动（不做访问控制、不限速）。首次部署后要看启动日志确认配置生效。
- 中转的 `Config` 没有 `deny_unknown_fields`：键名拼错会被悄悄忽略。
- `--dev`：明文 HTTP，默认端口 3340，忽略 TLS 相关配置；与"`cert_mode = "LetsEncrypt"` 且开启 QUIC 地址发现"的组合不兼容（会报 `--dev is incompatible with cert_mode LetsEncrypt`）。
- 默认端口：HTTP 80、HTTPS 443、QUIC 地址发现 UDP 7842、指标 9090。上游 Dockerfile 里 `EXPOSE` 的 3478/udp 是旧的 STUN 端口，1.4.1 不用。
- Windows 上 `[::]` 只监听 IPv6（本机开发时用 `127.0.0.1` 连不上，要么连 `[::1]`，要么把 `http_bind_addr` 设成 `127.0.0.1:3340`）。Linux 容器里不存在这个问题。

## 10. 容器化与部署要点

这一节是给编写 `Dockerfile`、`docker-compose.yml`、`deploy/README.md` 的同事的依据。**容器部分我没有做，也没有验证**（当时本机 Docker 没在运行）。

### 10.1 `ferrybeam-server` 进程

- 构建：`cargo build --release --locked -p ferrybeam-server`。工作区成员是 `crates/*`，所以构建上下文里要有根目录的 `Cargo.toml`、`Cargo.lock` 和**全部** `crates/*/Cargo.toml`（含 core、cli），否则工作区解析失败。需要 C 编译器（内置编译的 SQLite 和 ring）；不需要 OpenSSL、NASM、CMake。产物是单个可执行文件。Linux 下的构建我没有做过（只在 Windows msvc 上编译和测试）——**Linux 构建未验证**。
- 运行时不需要 CA 证书包（根证书编译在程序里）。
- 启动：`ferrybeam-server --config /etc/ferrybeam/server.toml`，也可以完全不用配置文件、只用 `FERRYBEAM__*` 环境变量。
- 健康检查：`ferrybeam-server --healthcheck`（探测配置里的监听地址，`0.0.0.0` 会换成 `127.0.0.1`），所以镜像里不需要 curl。
- 停止：收到 SIGINT / SIGTERM 后停止接受新连接，等在途请求和推送完成（最多 `shutdown_grace_secs`，默认 10 秒）再退出。容器的停止超时要大于这个值。优雅关闭的逻辑有进程内测试；**真实进程上的信号处理未验证**。
- 需要挂载的路径：
  - 数据库所在目录（可写、持久）。例如 `server.database = /data/ferrybeam.sqlite`，挂载 `/data`。备份时连同 `-wal`、`-shm` 一起，或者用 `sqlite3 … ".backup"`。
  - 配置文件（只读，可选）。
  - FCM 服务账号 JSON（只读，可选），路径写在 `push.fcm.service_account_file`。根目录 `.gitignore` 已忽略 `/deploy/secrets/` 和 `**/service-account*.json`。
- 需要暴露的端口：
  - 公共监听（示例 `0.0.0.0:8080`）：`/healthz` 和 `/v1/*`。程序自己不做 TLS，**前面必须有做 TLS 终结的反向代理**。代理不得改写路径；要把真实客户端地址放进请求头，并配置 `trusted_proxy_header` 和 `trusted_proxies`（代理在容器网络里的地址段）。
  - 内部监听（示例 `0.0.0.0:8081`，`server.internal_listen`）：只有 `/internal/relay-auth` 和 `/healthz`。**不要发布到宿主机或公网**，只让 `iroh-relay` 容器访问。不配 `internal_listen` 时回调在公共监听上，那就必须让反向代理拦掉 `/internal/`。
- 服务器时钟要准（NTP），否则所有请求都会因时间戳窗口被拒。

### 10.2 `iroh-relay` 进程

- 官方镜像 `n0computer/iroh-relay`，Docker Hub 上有标签 `v1.4.1`（amd64、arm64）。建议固定这个标签，不用 `latest`——配置键是按 1.4.1 核实的。镜像的入口是 `/iroh-relay`，默认参数是一个空字符串，所以**必须覆盖命令**：`--config-path /config/iroh-relay.toml`。
- 配置文件：以 `deploy/relay/iroh-relay.toml.template` 为模板，部署者改 `hostname` 和 `contact` 两处。TOML 里不能引用环境变量，所以这两个值只能写在文件里。
- 挂载：配置文件（只读）；证书目录（`[tls] cert_dir`，示例是 `/certs`，可写、持久——Let's Encrypt 的证书缓存在这里，丢了会重新签发，频繁重签会撞上签发频率限制）。
- 端口：TCP 443（中转协议本身，也是 Let's Encrypt TLS-ALPN-01 验证用的端口）、TCP 80（开了 TLS 之后只剩联网探测页）、UDP 7842（QUIC 地址发现，设备靠它得知自己的公网地址来打洞；不开的话更多流量会停在限速的中转上）。9090 是指标端口，不要对公网开放。
- 环境变量 `IROH_RELAY_HTTP_BEARER_TOKEN`：回调令牌。

### 10.3 两个进程如何互相访问

- 只有一个方向：`iroh-relay` → `ferrybeam-server`。中转配置里 `access.http.url = "http://ferrybeam-server:8081/internal/relay-auth"`（同一个容器网络里用服务名，明文 HTTP 即可；主机名和端口要与 `server.internal_listen` 对上）。
- 两边用同一个共享秘密：服务端的 `FERRYBEAM__RELAY__AUTH_TOKEN`（即 `relay.auth_token`）= 中转的 `IROH_RELAY_HTTP_BEARER_TOKEN`。
- 启动顺序：先起 `ferrybeam-server` 并等它健康，再起中转。服务端不可达期间中转拒绝所有新连接（失败即拒绝）。
- `ferrybeam-server` 不访问中转。它的对外访问只有推送服务：FCM 的 `oauth2.googleapis.com`、`fcm.googleapis.com`，APNs 的 `api.push.apple.com`、`api.sandbox.push.apple.com`，都是 443 端口。

### 10.4 必须由部署者提供的东西

| 项目 | 用途 |
|---|---|
| 中转回调令牌（随机串，例如 `openssl rand -hex 32`） | 两个进程共用，见 10.3 |
| 两个域名，各自解析到服务器 | 一个给中转（写进 `[tls] hostname`），一个给接口（反向代理的站点名） |
| Let's Encrypt 联系邮箱 | 中转配置的 `[tls] contact` |
| 接口域名的 TLS 证书 | 由反向代理负责（自动签发或手工提供） |
| Firebase 服务账号 JSON（可选） | FCM 推送；没有就不推送，其余功能正常 |
| APNs 密钥 `AuthKey_<Key ID>.p8` 和 Key ID（可选） | iPhone 推送（3.1 节）；没有就不推送，其余功能正常 |
| 设备总数上限 `MAX_DEVICES` / `limits.max_devices` | **必须设置**：默认 0 = 不限，任何人都能登记并使用中转（见第 5 节的提醒） |
| 防火墙放行 | TCP 80、443，UDP 7842，以及接口对外的端口 |

### 10.5 一个没有解决的部署问题：单机单 IP 时 443 端口归谁

中转要自己占用 443（它自己做 TLS，QUIC 地址发现也要用它的证书），接口也需要 HTTPS。同一个 IP 上两者不能都占 443。可选的做法，**都没有验证过**：

1. 接口用另一个端口（例如 8443）或另一个 IP / 另一台机器。最简单，但接口域名的证书签发要想办法（80 和 443 都被中转占着时，自动签发只能走 DNS 验证，或者把中转的 80 端口让给反向代理来做 HTTP 验证）。
2. 在 443 前面放一个按 SNI 分流的四层代理：中转域名原样透传给中转，接口域名在代理上终结 TLS。
3. 让反向代理终结所有 TLS、中转跑明文。这样会失去 QUIC 地址发现（它要求中转自己有 TLS 配置），不建议。

请主管定一个方案；它不影响服务端代码。

## 11. 已知风险与滥用面

1. **任何人都能登记设备。** 没有账号体系，只要会按 7.1 签名（协议是公开的），随便生成一把密钥就能 `PUT /v1/device`，登记成功就能通过中转回调使用中转。所以"访问控制"实际只挡得住不知道本协议的客户端。现有的缓解只有：按 IP 限速、`max_devices` 总量上限（默认不限，**自建或小范围部署建议设上**）、180 天不活跃自动注销、中转自身的每连接 128 KiB/s。要真正解决需要账号或设备证明（如 Play Integrity），超出第一期范围。
2. **中转限速是按连接的，不是按设备或按 IP 的。** 一个人可以开很多密钥、很多连接来叠加带宽。上游的新连接速率限制在 1.4.1 里没有实现。中转没有流量总量上限（规格 7.4 也说了第一期没有每日限量）。
3. **推送轰炸。** 在接收方 `allow` 里的设备可以用投递（每封信一条推送）和唤醒来消耗对方电量和我们的 FCM / APNs 配额。上限是按设备限速（每分钟 300 次请求）、信箱 1 MB、唤醒每分钟 6 次。`allow` 之外的设备做不到。被移出圈的设备要等接收方重新 `PUT /v1/device` 之后才失去投递权。
4. **服务端能看到的元数据。** 谁给谁在什么时间投递了多大的信封、每台设备的 `allow` 名单（即圈的成员关系）、IP 地址、推送令牌。内容看不到。另外信封 id 是全局递增的，客户端能由此估计全服务器的投递总量。
5. **404 与 403 的区别可以用来探测某个公钥是否已登记**（规格要求区分这两个错误码）。公钥是随机的，无法枚举，只能验证已知的公钥。
6. **内嵌进推送的信封会经过 Google 或 Apple。** 信封是端到端加密的，但规格已注明没有前向保密。
7. **按 IP 限速依赖部署配置。** 反向代理后面如果没配 `trusted_proxy_header` / `trusted_proxies`，所有用户会被当成同一个 IP 一起限速；配成信任过宽的网段则可以被伪造请求头绕过。
8. **`/internal/relay-auth` 暴露到公网的后果**：只是多一个需要令牌的接口，令牌比较是常数时间的，但没有对它做限速。用 `internal_listen` 把它放到内网监听可以彻底避免。
9. **慢速连接。** 每个请求有 30 秒总超时（包含读请求体），但请求头阶段的慢速攻击和最大连接数要靠前面的反向代理挡。
10. **单进程、单 SQLite 连接。** 所有数据库操作串行执行，对这个负载足够，但不能多实例横向扩展；限速状态也只在单进程内存里。
11. **重放防护与时钟。** 服务器时钟向后跳变超过 5 分钟时，已清理掉的 Nonce 对应的旧请求理论上可以被重放一次。
12. **数据库丢失的后果**：登记和信箱都没了，设备读信箱会得到 404，需要重新登记（客户端可据此自愈）；期间中转拒绝所有设备。
13. **签名不覆盖主机名（跨服务端重放）。** 7.1 的签名内容里没有服务端的主机名，Nonce 也只在单个服务端内去重，所以一份签过名的请求
    在 5 分钟内可以被原样重放到另一台 FerryBeam 服务端（前提是拿到了请求：例如对方运营者本人，或 TLS 被中间人）。
    同一设备在两台服务端都登记时，可借此替它读信箱、确认（删除）信封、注销登记或重复同一次登记。信封是端到端加密的，读不到内容。
    修复需要改签名格式（契约变更，涉及客户端库、服务端、测试向量和规格），尚未决定。

## 12. 尚未完成与未验证的事项

未完成：

- `deploy/Dockerfile`、`deploy/docker-compose.yml`、`deploy/README.md`（已移交，依据见第 10 节）。
- 单机单 IP 的 443 端口方案（10.5）。

未验证：

- 真实 FCM：令牌交换、`messages:send` 的请求格式和错误响应形状，都只对着模拟服务端测过。
- 真实 APNs：JWT、请求头、两种消息的格式和错误响应，都只对着模拟服务端测过（3.1 节）。
- 容器：镜像构建、compose 编排、Linux 下的编译与运行。
- `iroh-relay` 的生产模式：Let's Encrypt 签发、HTTPS、QUIC 地址发现。只验证了 `--dev` 明文模式下的限速配置加载和访问回调。**限速的实际效果（是否真的把流量压到 128 KiB/s）没有测量**，只确认了配置值被中转正确读取。
- 真实进程上的 SIGTERM / Ctrl+C 优雅关闭（逻辑有进程内测试）。
- 反向代理后的整条链路（真实 IP 的解析逻辑有测试，但没有接真实的 nginx / Caddy）。
- 第 6 节里把 iroh `SecretKey` 包成 `RequestSigner` 的示例代码没有编译过。

## 13. 测试与本机运行

所有 cargo 命令都要先加载环境，并使用独立的输出目录：

```
source /d/pro/anysend/scripts/env.sh
export CARGO_TARGET_DIR='D:\pro\anysend\target-server'
cargo test -p ferrybeam-api -p ferrybeam-server
cargo clippy --all-targets -p ferrybeam-api -p ferrybeam-server
```

测试分布：`ferrybeam-api` 的单元测试（签名向量、验签、类型的 JSON 形状）；`ferrybeam-server` 的单元测试（配置、数据库、限速器、真实 IP、FCM 的辅助函数）和集成测试 `tests/`：`auth.rs`（鉴权）、`api.rs`（每个接口的成功与错误路径）、`limits.rs`（限额、过期清理、限速、真实 IP）、`relay_auth.rs`（中转回调）、`fcm.rs`（模拟 FCM）、`lifecycle.rs`（优雅关闭、重启后数据仍在）、`log_redaction.rs`（日志不泄露）。集成测试在进程内起真实的 HTTP 服务，用临时 SQLite 文件和可拨动的时钟。

本机起服务并走一遍：

```
cargo run -p ferrybeam-server -- --config deploy/dev/ferrybeam-server.toml
cargo run -p ferrybeam-api --features client --example walkthrough -- http://127.0.0.1:8080
```

配合本机中转（需要自行安装 `iroh-relay` 1.4.1，例如 `cargo install iroh-relay --version 1.4.1 --features server --locked`）：

```
IROH_RELAY_HTTP_BEARER_TOKEN=dev-relay-token iroh-relay --dev --config-path deploy/dev/iroh-relay.toml
```
