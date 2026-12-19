# FerryBeam 服务端部署（Docker Compose，单机单 IP）

两个进程：官方 `iroh-relay`（限速中转）和 `ferrybeam-server`（接口、信箱、推送、中转访问回调）。两个域名共用一个 IPv4 的 TCP 443。

```
互联网                               compose 网络 ferrybeam（172.30.0.0/24）
TCP 443  ──> edge（nginx，四层，按 SNI 透传，172.30.0.10）
               ├─ SNI = RELAY_HOSTNAME ──（原样 TLS）──────────────> relay:443（中转自己做 TLS）
               └─ SNI = API_HOSTNAME ──（PROXY 头 + 原样 TLS）─────> api-tls:443（Caddy，172.30.0.11）
                                                                     └─ HTTP ──> server:8080
TCP 80   ──> relay:80     联网探测页 /generate_204（iroh 客户端用 http://<中转域名>/generate_204 探测）
UDP 7842 ──> relay:7842   QUIC 地址发现
             relay ──> server:8081 /internal/relay-auth（只在 compose 网络内，不映射到宿主机）
```

| 文件 | 作用 |
|---|---|
| `Dockerfile` | 多阶段构建 `ferrybeam-server`；运行镜像为 distroless `cc-debian13:nonroot`（uid 65532，无 shell），自带 `HEALTHCHECK` |
| `docker-compose.yml` | 生产编排：`server`、`relay`、`api-tls`、`edge` |
| `docker-compose.dev.yml` | 本机明文开发编排（只有 `server` + `relay --dev`） |
| `.env.example` | 域名、邮箱、共享秘密、限速等全部部署参数的模板 |
| `relay/iroh-relay.toml.template` | 中转配置模板（`${变量}` 从 `.env` 填） |
| `relay/entrypoint.sh` | 中转启动前的渲染与校验（见"三个坑"） |
| `relay/healthcheck.sh` | 中转的健康检查 |
| `edge/nginx.conf`、`edge/edge.conf.stream-template` | SNI 分流 |
| `caddy/Caddyfile` | 接口域名的 TLS 与反向代理 |
| `iroh-relay.example.toml`、`ferrybeam-server.example.toml` | 不用 Docker 时的带注释参考配置；compose 不读它们 |

## 1. 证书怎么签、80 端口给谁

| | 验证方式 | 依据 | 需要 80 吗 |
|---|---|---|---|
| 中转（`cert_mode = "LetsEncrypt"`） | **只有 TLS-ALPN-01**，在 443 上完成 | 中转用 `tokio-rustls-acme` 0.9.1，源码只实现 `tls-alpn-01`（找不到时报 `NoTlsAlpn01Challenge`） | 不需要 |
| 接口（Caddy） | 默认 HTTP-01 + TLS-ALPN-01；这里**关掉 HTTP-01**，只用 TLS-ALPN-01 | Caddy 文档 `tls` 指令的 `disable_http_challenge` | 不需要 |

edge 只读 ClientHello 里的 SNI，不终结 TLS，所以 Let's Encrypt 发来的 TLS-ALPN-01 验证连接（SNI = 被验证的域名，ALPN = `acme-tls/1`）会原样到达对应的后端，两边都能在"只有 443 透传"的条件下签发。

80 端口因此直接给中转：iroh 客户端的联网探测（captive portal）请求的是 `http://<中转域名>/generate_204`（iroh 1.4.1 `net_report/reportgen.rs`），固定 80 端口。Caddy 不占宿主机 80，也不做 HTTP→HTTPS 跳转（接口客户端本来就用 HTTPS）。

## 2. 真实客户端 IP

- **接口**：edge 给发往 Caddy 的每条连接加 PROXY protocol 头；Caddy 的 `proxy_protocol` 监听包装器只接受 edge（172.30.0.10）发的头，于是 Caddy 看到的对端就是真实客户端，再把它写进 `X-Forwarded-For`（Caddy 默认不信任任何上游，所以客户端自己伪造的 `X-Forwarded-For` 会被替换而不是追加）。`ferrybeam-server` 配置为只信任 Caddy（172.30.0.11/32）给的这个头。
- **中转**：iroh-relay 不支持 PROXY protocol，所以中转连接走 edge 内部一跳（`127.0.0.1:7443`）去掉 PROXY 头再转给中转。**中转看到的 TCP 源地址都是 edge 的地址。影响仅限日志**：1.4.1 源码里 TCP 对端地址只用于 debug 日志（`server.rs`、`http_server.rs`），访问控制按设备公钥（回调）、限速按连接，都与 IP 无关。QUIC 地址发现走 UDP 7842，由 Docker 直接 DNAT 到中转，源地址保留（IPv4），所以设备得知的公网地址是对的。需要追查某个中转连接来自哪个 IP 时，看 edge 的日志（每条连接一行：真实地址、SNI、上游、字节数、时长）。
- **IPv6 注意**：Docker 默认没开 IPv6 时，发往宿主机 IPv6 的连接由 docker-proxy 用户态转发，源地址会变成网桥网关地址（172.30.0.1）——对接口来说这意味着所有 IPv6 用户共享一个限速桶，对 QUIC 地址发现来说设备会得到错误的地址。**建议先只配 A 记录、不配 AAAA。** 要支持 IPv6，需在 Docker 守护进程里开启 IPv6（`"ipv6": true, "ip6tables": true`）并给 compose 网络加 IPv6 子网，这套配置没有验证过。

## 3. 从一台全新的 Linux 云主机开始

前提：一个公网 IPv4；Docker Engine 24+ 与 compose 插件（`docker compose version`）；时钟由 NTP 同步（`timedatectl` 显示 `System clock synchronized: yes`）——**时钟偏差超过 5 分钟时所有接口请求都会被拒**。

### 3.1 DNS

两个 A 记录指向本机 IPv4，例如 `relay.example.com`、`api.example.com`。域名用小写。如果域名有 CAA 记录，要允许 `letsencrypt.org`。等 `dig +short <域名>` 返回本机地址再继续，否则签发会失败并消耗 Let's Encrypt 的失败配额。

### 3.2 防火墙 / 安全组

入站放行：**TCP 80、TCP 443、UDP 7842**（以及 SSH）。其余都不要开，特别是 8080、8081、9090 不会也不应映射到宿主机。
出站需要：443 到 Let's Encrypt、`oauth2.googleapis.com`、`fcm.googleapis.com`；53（DNS）。
注意 Docker 发布的端口会绕过 `ufw` 的规则，以云厂商的安全组为准。

### 3.3 取代码、填 `.env`

```sh
git clone <仓库地址> ferrybeam && cd ferrybeam
# 仓库根目录要有 .dockerignore（内容见第 10 节），否则构建上下文会带上 target/ 和 app/。
cd deploy
cp .env.example .env
chmod 600 .env
openssl rand -hex 32          # 结果填到 .env 的 RELAY_AUTH_TOKEN=
vi .env                        # RELAY_HOSTNAME、API_HOSTNAME、ACME_CONTACT、MAX_DEVICES ...
```

第一次上线可以先把 `RELAY_PROD_TLS=false`（中转用 Let's Encrypt 测试环境，证书不受信任但不消耗正式配额），确认链路通了再改回 `true` 并删掉中转证书卷重签（见第 6 节）。Caddy 签发失败时会自动退到测试环境重试，无需设置。

`.env` 不要在 Windows 上编辑后带着 CRLF 上传；`relay/entrypoint.sh` 会因为域名里多了 `\r` 而拒绝启动。

### 3.4 启动

```sh
docker compose up -d --build
docker compose ps
```

启动顺序由 compose 保证：`server` 健康、`edge` 已启动 → `relay`、`api-tls`。edge 必须先起来，因为两边的 TLS-ALPN-01 验证连接都要经过它（edge 按连接解析后端名字，所以不依赖后端先启动）；反过来的话 Caddy 第一次签发会失败并退避一分钟左右。首次构建 Rust 约 1～2 分钟（本机实测 75 秒，镜像 41 MB）。

`relay` 的停止信号是 SIGINT：iroh-relay 1.4.1 只处理 Ctrl+C，作为 1 号进程会忽略 Docker 默认的 SIGTERM，最后被强杀（实测退出码 137；改成 SIGINT 后 0.7 秒正常退出）。

### 3.5 验证

```sh
# 1) 四个服务都在运行，server 和 relay 是 (healthy)
docker compose ps

# 2) 中转的配置确实被读到了（见第 5 节）
docker compose logs relay | grep relay-entrypoint
#   relay-entrypoint: configuration verified: rate limit 131072 B/s (burst 262144), access = HTTP callback, hostname relay.example.com

# 3) 接口：证书与健康检查（第一次要等 Caddy 签完证书，通常一分钟内）
curl -sS https://api.example.com/healthz
docker compose logs api-tls | grep -i -E 'certificate obtained|error'

# 4) 中转：证书和联网探测
curl -sS -o /dev/null -w '%{http_code}\n' http://relay.example.com/generate_204   # 204
echo | openssl s_client -connect relay.example.com:443 -servername relay.example.com 2>/dev/null | openssl x509 -noout -issuer -dates
docker compose logs relay | grep -i -E 'acme|error'

# 5) 真实 IP：发一个未签名的请求（预期 401），server 访问日志里的 ip 应是你自己的公网 IP，
#    而不是 172.30.0.x（/healthz 和回调只在 debug 级别记日志，所以用 /v1/ 路径）
curl -sS https://api.example.com/v1/mailbox
docker compose logs server | grep '/v1/mailbox' | tail -3

# 6) 中转回调：临时把 .env 的 SERVER_LOG_LEVEL 设为 info,ferrybeam_server=debug 并
#    docker compose up -d server，用手机 App 连一次中转，server 日志里应出现
#    /internal/relay-auth 的请求；确认后改回 info
docker compose logs server | grep relay-auth | tail
```

UDP 7842 是否通，只能从客户端侧验证（App 的网络诊断里能拿到自己的公网地址即为通）。

## 3.6 与同机的其他服务共用 443（可选）

`edge` 只认 `RELAY_HOSTNAME` 和 `API_HOSTNAME` 两个 SNI；其余连接（包括没有 SNI 的）都交给扩展点 `127.0.0.1:7445`，
默认那里没有监听，连接被断开。同机另有自己做 TLS 的服务也要用 443 时，在一份**放在检出目录之外**的 nginx stream 配置里
为 `127.0.0.1:7445` 写一个 server（写法见仓库里的 `edge/custom.conf`），在 `.env` 里设 `EDGE_CUSTOM_CONF=<它的路径>`，
然后 `docker compose up -d`（第一次设 `EDGE_CUSTOM_CONF` 时挂载路径变了）；之后只改那份文件的内容时用 `docker compose restart edge`。仓库里的 `edge/custom.conf` 是空的，更新时会被覆盖，不要在服务器上改它。

转过去的连接仍是加密的、不带 PROXY 头。那个域名不需要 DNS 记录，也不要为它申请公开证书（会进证书透明日志）；
SNI 在网络上是明文的，它只是分流条件，不是访问控制。同一 IP 上的其他服务若被某些网络封锁，FerryBeam 的中转在那些网络里也会一起不可用。

## 4. 日志

```sh
docker compose logs -f server        # 接口访问日志（真实 IP、方法、路径、状态、耗时）
docker compose logs -f relay         # 中转；源地址都是 edge
docker compose logs -f edge          # 每条 443 连接：真实地址、SNI、去向、字节数
docker compose logs -f api-tls       # 证书签发、续期、接口访问
```

日志由 Docker 的 json-file 驱动按 10 MB × 5 个文件轮转。服务端日志不含请求体、令牌和信封内容。

**不要把中转的日志级别调到 `iroh_relay=debug`**：iroh-relay 1.4.1 启动时会把整个配置结构用 debug 级别打印出来，其中包括回调令牌（`bearer_token: Some("...")`，已用真实二进制确认）。

## 5. 三个坑，以及 compose 里的防线

1. 中转的参数是 **`--config-path`**（短参数 `-c`），**不是 `--config`**。上游 `docker/README.md` 的写法与 1.4.1 不符。
2. `--config-path` 指向的文件**不存在**时，中转不报错，用内置默认值启动：**不限速、不鉴权**（谁都能用）。已用真实二进制确认：此时它的配置里是 `client_rx: None`、`access: AllowAll`。
3. 中转的配置结构没有 `deny_unknown_fields`，**拼错的键名、段名被静默忽略**（例如 `[limit.client.rx]` 等于没写限速，`[acess.http]` 等于不鉴权）。

所以 `relay` 服务不直接运行 iroh-relay，而是先跑 `relay/entrypoint.sh`：

1. 用 `.env` 里的变量渲染 `relay/iroh-relay.toml.template`；变量缺失或为空、格式不对（域名、邮箱、限速必须是 1..4294967295 的整数）都拒绝启动。
2. **白名单检查**：只允许 iroh-relay 1.4.1 认识的段和键（按 `src/main.rs` 的 `Config`、`TlsConfig`、`Limits`、`RateLimitConfig`、`HttpAccessConfig` 整理）；出现未知的段或键、缺少 `tls.hostname` / `tls.cert_mode` / 限速 / 回调地址、或者文件里写了 `bearer_token`，都拒绝启动，并指出哪一行。
3. **用真实二进制试加载**：把渲染结果去掉 `[tls]` 和对外端口，在容器内 127.0.0.1 上用 debug 日志跑 3 秒（此时环境里没有令牌，日志里不会出现秘密），确认中转自己解析出来的限速值等于 `.env` 里的值、访问控制是 HTTP 回调。
4. 把验证过的值和配置文件的 SHA-256 记下来，然后 `exec /iroh-relay --config-path /run/iroh-relay/iroh-relay.toml`。
5. 健康检查 `relay/healthcheck.sh` 每 30 秒确认：验证过的限速值仍等于当前 `.env` 的值、配置文件没被改过、1 号进程确实带着 `--config-path <那个文件>` 在跑、80 端口的探测页有响应。任何一条不满足，`docker compose ps` 里就是 `unhealthy`。

任何一步失败，中转容器都会退出（`restart: unless-stopped` 会反复重启），日志里有以 `relay-entrypoint: FATAL:` 开头的原因：`docker compose logs relay | grep FATAL`。

**升级 iroh-relay 版本时**：先对照新版本源码的 `Config` 结构更新 `entrypoint.sh` 里的白名单和试加载时比对的 debug 输出格式，再改镜像标签。不要用 `latest`。

## 6. 运维

### 调中转限速

改 `.env` 里的 `RELAY_RATE_BYTES_PER_SECOND`（持续速率，字节/秒，按连接计，只限制客户端发给中转的方向）和 `RELAY_RATE_BURST_BYTES`（令牌桶容量），然后：

```sh
docker compose up -d relay          # 环境变量变了，compose 会重建 relay
docker compose logs relay | grep relay-entrypoint
docker compose ps relay             # 等到 (healthy)
```

重建会断开所有中转连接（客户端会自动重连）。`limits.accept_conn_limit` / `accept_conn_burst` 在 1.4.1 里没有实现，设了也无效，所以没有放进 `.env`。

### 接入 FCM 推送

```sh
mkdir -p secrets
cp ~/firebase-service-account.json secrets/fcm.json   # deploy/secrets/ 已被 .gitignore 忽略
chmod 644 secrets/fcm.json                              # 容器内是 uid 65532，必须可读
# .env：FCM_SERVICE_ACCOUNT_FILE=/secrets/fcm.json
docker compose up -d server
docker compose logs server | tail
```

想收紧权限可以 `chown 65532:65532 secrets/fcm.json && chmod 400 secrets/fcm.json`。留空 `FCM_SERVICE_ACCOUNT_FILE` 就是不推送，其他功能正常。

### 其他服务端参数

`.env` 只暴露了常用的几个。其他键（见 `ferrybeam-server.example.toml`）可以在 `docker-compose.yml` 的 `server.environment` 里加 `FERRYBEAM__<段>__<键>: 值`，或者挂载一个 TOML 文件并设 `FERRYBEAM_CONFIG`（环境变量优先于文件）。检查最终配置（秘密已遮盖）：

```sh
docker compose run --rm --no-deps server --check
```

### 升级

服务器上的检出目录不是 git 仓库时，在开发机的仓库根目录上传：
`git archive --format=tar HEAD Cargo.toml Cargo.lock .dockerignore crates deploy | ssh <服务器> 'cd <检出目录> && tar -xf -'`
（`.env` 和放在检出目录之外的 `EDGE_CUSTOM_CONF` 不受影响）。然后**按改动的内容选一种做法，能不构建镜像就不构建**：

| 改了什么 | 怎么生效 |
|---|---|
| 服务端代码（`crates/`、`Cargo.lock`）或 `Dockerfile` | 只有这种情况需要构建镜像，见下面的命令 |
| `.env` 或 `docker-compose.yml` | `docker compose up -d`：compose 发现定义变了，只重建受影响的容器，不构建镜像 |
| 挂载进容器的配置文件：`edge/`、`caddy/`、`relay/` 下的文件，`EDGE_CUSTOM_CONF` 指向的文件 | `docker compose restart <服务名>`（`edge` / `api-tls` / `relay`） |

挂载的配置文件改了，`up -d` 不会有反应：它只比较容器的定义（镜像、环境变量、挂载了哪个路径），不看文件内容；
而 nginx、Caddy、中转都只在启动时读配置。`restart` 会重新挂载并重新启动进程，一定读到新内容。
（`docker compose exec edge nginx -s reload` 能不断开现有连接，但单个文件挂载绑定的是文件本身：编辑器若是"写新文件再替换"，
容器里看到的仍是旧内容，reload 无效，这时还是要 restart。）

服务端代码有改动时：

```sh
docker tag ferrybeam-server:local ferrybeam-server:prev   # 出问题时把 .env 的 FERRYBEAM_IMAGE_TAG 改为 prev 再 up -d
docker compose build server          # 这台 2 核的机器约 3.5 分钟
docker compose up -d                 # 只重建有变化的服务
docker image prune -f
```

`server` 停止时最多等 `shutdown_grace_secs`（10 秒）完成在途请求，compose 给了 20 秒。

### 备份 SQLite

运行镜像里没有 `sqlite3`，用一个临时容器在线备份（SQLite 的 `.backup` 在服务运行时也是一致的）：

```sh
mkdir -p backup
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'apk add -q sqlite && sqlite3 /data/ferrybeam.sqlite ".backup /backup/ferrybeam-$(date +%F-%H%M).sqlite"'
```

（卷名是 `<项目名>_server-data`，项目名在 compose 文件里固定为 `ferrybeam`；`docker volume ls` 可确认。）

恢复：

```sh
docker compose stop relay server
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'rm -f /data/ferrybeam.sqlite-wal /data/ferrybeam.sqlite-shm && cp /backup/<文件> /data/ferrybeam.sqlite && chown 65532:65532 /data/ferrybeam.sqlite'
docker compose up -d
```

数据库丢失的后果：登记和信箱全部丢失，设备需要重新登记，期间中转拒绝所有设备。证书卷（`ferrybeam_relay-certs`、`ferrybeam_caddy-data`）丢了只是重新签发，但频繁重签会撞上 Let's Encrypt 的频率限制（同一组域名每周 5 张），**不要随手 `docker compose down -v`**。

### 从测试证书切到正式证书（中转）

```sh
# .env：RELAY_PROD_TLS=true
docker compose stop relay
docker volume rm ferrybeam_relay-certs
docker compose up -d relay
```

## 7. 常见故障

| 现象 | 排查 |
|---|---|
| `relay` 反复重启 | `docker compose logs relay \| grep FATAL`：环境变量没填、模板里有未知键、试加载结果与 `.env` 不符 |
| `relay` 显示 `unhealthy` | `docker inspect --format '{{json .State.Health}}' ferrybeam-relay-1`，输出里有 `unhealthy: <原因>` |
| 中转拒绝所有设备 | `server` 是否健康；两边令牌是否一致（都来自 `RELAY_AUTH_TOKEN`，改了要 `docker compose up -d` 让两边都重建）；`server` 日志里 `/internal/relay-auth` 的状态码（401 = 令牌不对；这条日志是 debug 级别，见 3.5 第 6 步） |
| 证书签不下来 | DNS 是否已指向本机；安全组是否放行 TCP 443；CAA 记录；是否撞上频率限制（`docker compose logs relay api-tls`）；`edge` 是否在运行 |
| 接口请求全部 401 | 服务器时钟（NTP）；客户端时钟 |
| 所有用户一起被限速（429） | server 日志里客户端 IP 是不是都是 `172.30.0.x`：检查 `api-tls` 的地址是否仍是 172.30.0.11，Caddyfile 的 `allow` 是否是 edge 的地址；IPv6 客户端见第 2 节 |
| `docker compose up` 报子网冲突 | 172.30.0.0/24 已被占用。要改的地方有四处：compose 的 `subnet`、两个 `ipv4_address`、`FERRYBEAM__SERVER__TRUSTED_PROXIES`、Caddyfile 的 `allow` |
| 80 / 443 端口被占用 | 宿主机上已有 nginx / apache：`ss -ltnp 'sport = :443'` |
| `server` 起不来，提示数据库无法打开 | `/data` 不可写。命名卷会自动继承镜像里的属主；如果改成了宿主机目录挂载，要 `chown -R 65532:65532 <目录>` |
| 容器里的脚本报 `\r` 相关错误 | 在 Windows 上检出时换行被改成了 CRLF；`deploy/.gitattributes` 已要求 LF，重新检出即可 |

## 8. 本机开发编排

```sh
cd deploy
docker compose -f docker-compose.dev.yml up -d --build
curl http://127.0.0.1:8080/healthz
curl -i http://127.0.0.1:3340/generate_204
docker compose -f docker-compose.dev.yml logs
docker compose -f docker-compose.dev.yml down -v
```

使用 `ferrybeam-server.dev.toml` 与 `iroh-relay.dev.toml`（明文、公开的开发令牌）。中转与服务端共用一个网络命名空间，所以开发配置里的 `http://127.0.0.1:8081` 回调地址不用改。开发编排**没有**第 5 节的校验。

## 9. 已在本机验证过的部分（Docker Desktop 29.8.2，2026-11-15）

- 镜像构建（`--locked`）成功；`server` 在只读根文件系统、去掉全部权限、uid 65532 下正常运行并 healthy；SIGTERM 后正常退出（退出码 0）。
- 开发编排：未登记的设备连中转被拒（`The relay denied our authentication`，server 日志 `registered=false`），用 `ferrybeam-api` 的 `register` 示例登记后再连被放行（`registered=true`）。
- 容器里（busybox）的 `relay/entrypoint.sh`、`relay/healthcheck.sh`：正常配置启动并 healthy；拼错段名、模板限速与 `.env` 不符、缺环境变量都拒绝启动；健康检查能发现限速值变化和配置文件被改；日志里不出现令牌。
- 生产编排：用本地 ACME 测试服务器 Pebble 代替 Let's Encrypt（Pebble 的 TLS-ALPN-01 验证连到 edge 的 443），**中转和 Caddy 都通过 SNI 透传签到了证书**；中转重启后用缓存证书不重签；接口经 edge → Caddy → server，server 日志里的客户端 IP 是 edge 看到的真实源地址（从 172.30.0.50 发请求，日志就是 `ip=172.30.0.50`），客户端伪造的 `X-Forwarded-For` 被忽略；未知 SNI 握手失败；8080 / 8081 / 9090 没有映射到宿主机；中转容器能用服务别名访问回调（正确令牌返回 `false`/`true`，错误令牌 401）；`nginx -t`、`caddy validate` 通过；第 6 节的备份命令和 `--check` 可用。

没有验证的：真实 Let's Encrypt 与公网 DNS；经 edge 的 TLS 中转连接上的回调（开发编排里验证的是明文中转）；UDP 7842 的 QUIC 地址发现；IPv6；限速的实际效果。

## 10. 仓库根目录的 `.dockerignore`（需要另外添加）

构建上下文是仓库根目录。建议内容：

```
# 只需要 Cargo.toml、Cargo.lock 和 crates/
/target
/target-*
/app
/docs
/scripts
/deploy
.git
.gitignore
**/*.rs.bk
**/*.local.toml
**/.env
**/service-account*.json
**/google-services.json
```

（`deploy/` 整个排除：Dockerfile 由 `-f` 指定，不需要在上下文里；这样 `deploy/.env` 和 `deploy/secrets/` 也不会进入构建上下文。）
