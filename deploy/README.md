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
| `.env.example` | **唯一需要手工复制并填写的文件**（复制为 `.env`）。其余文件原样上传，带 `template` 的由容器启动时用 `.env` 自动填 |
| `relay/iroh-relay.toml.template` | 中转配置模板（`${变量}` 从 `.env` 填） |
| `relay/entrypoint.sh` | 中转启动前的渲染与校验（见"三个坑"） |
| `relay/healthcheck.sh` | 中转的健康检查 |
| `edge/nginx.conf`、`edge/edge.conf.stream-template` | SNI 分流 |
| `caddy/Caddyfile` | 接口域名的 TLS 与反向代理 |
| `dev/` | 本机开发用的明文编排（`server` + `relay --dev`），上线不需要 |

## 1. 上线

前提：公网 IPv4；Docker 24+ 与 compose 插件；时钟由 NTP 同步（偏差超过 5 分钟，接口请求全部被拒）。

1. **DNS**：两个 A 记录指向本机，例如 `relay.example.com`、`api.example.com`。先不要配 AAAA（原因见第 2 节）。用 Cloudflare 时设为"仅 DNS"。
2. **安全组**：入站只放行 TCP 80、TCP 443、UDP 7842（加 SSH）。Docker 发布的端口会绕过 `ufw`，以云厂商安全组为准。
3. **上传代码并填 `.env`**：

   ```sh
   cd deploy
   cp .env.example .env && chmod 600 .env
   openssl rand -hex 32        # 填到 RELAY_AUTH_TOKEN
   vi .env                     # RELAY_HOSTNAME、API_HOSTNAME、ACME_CONTACT、MAX_DEVICES
   ```

   第一次建议 `RELAY_PROD_TLS=false`（中转用测试证书），验证通过后再切正式证书（见第 3 节）。
4. **启动**：`docker compose up -d --build`，然后 `docker compose ps`，`server` 和 `relay` 应为 `healthy`。
5. **验证**：

   ```sh
   docker compose logs relay | grep relay-entrypoint      # 应有 configuration verified 一行
   curl -sS https://api.example.com/healthz               # {"status":"ok"}
   curl -sS -o /dev/null -w '%{http_code}\n' http://relay.example.com/generate_204   # 204
   echo | openssl s_client -connect relay.example.com:443 -servername relay.example.com 2>/dev/null | openssl x509 -noout -issuer
   curl -sS https://api.example.com/v1/mailbox; docker compose logs server | grep /v1/mailbox | tail -1   # 日志里的 ip 应是你的公网 IP
   ```

   UDP 7842 是否通只能从客户端看（能打洞直连即为通）。

## 2. 注意事项

- **两张证书都只用 TLS-ALPN-01 在 443 上签发**，80 端口给中转的联网探测（`/generate_204`）。所以 edge 必须先于 `relay`、`api-tls` 启动，compose 已保证。
- **真实客户端 IP**：edge 给 Caddy 的连接加 PROXY 头，server 只信任 Caddy 传来的 `X-Forwarded-For`。中转看到的源地址都是 edge，只影响中转日志；要查某个中转连接的来源看 edge 日志。
- **先不要配 IPv6**：Docker 默认不处理 IPv6，IPv6 客户端的源地址会变成网桥地址，所有 IPv6 用户共享一个限速桶，中转的地址发现也会出错。
- **中转的三个坑**：参数是 `--config-path` 不是 `--config`；配置文件不存在时它以"不限速、不鉴权"静默启动；拼错的键名被静默忽略。
  所以 `relay` 先跑 `relay/entrypoint.sh`：渲染模板、白名单检查、用真实程序试加载并比对限速值，任一步失败就拒绝启动（`docker compose logs relay | grep FATAL`）。
  升级 iroh-relay 时要同步更新这个脚本里的白名单，镜像不要用 `latest`。
- **不要把中转日志调到 `iroh_relay=debug`**：它启动时会把回调令牌打进日志。
- **`relay` 的停止信号是 SIGINT**（它不处理 SIGTERM），compose 已设好。
- **不要随手 `docker compose down -v`**：会删掉数据库和证书卷。重签证书有频率限制（同一组域名每周 5 张）。
- 在 Windows 上编辑过的 `.env` 不要带着 CRLF 上传，中转会因域名里多了 `\r` 拒绝启动。

## 3. 运维

```sh
docker compose logs -f server    # 接口访问日志（真实 IP、路径、状态）；relay / edge / api-tls 同理
```

**升级**：服务器上不是 git 仓库时，在开发机仓库根目录上传：

```sh
git archive --format=tar HEAD Cargo.toml Cargo.lock .dockerignore crates deploy | ssh <服务器> 'cd <检出目录> && tar -xf -'
```

`.env` 和 `EDGE_CUSTOM_CONF` 指向的文件不受影响。然后按改动选一种，能不构建镜像就不构建：

| 改了什么 | 怎么生效 |
|---|---|
| 服务端代码（`crates/`、`Cargo.lock`）或 `Dockerfile` | `docker tag ferrybeam-server:local ferrybeam-server:prev && docker compose build server && docker compose up -d`；出问题时把 `.env` 的 `FERRYBEAM_IMAGE_TAG` 改为 `prev` 再 `up -d` |
| `.env` 或 `docker-compose.yml` | `docker compose up -d` |
| 挂载的配置文件（`edge/`、`caddy/`、`relay/`、`EDGE_CUSTOM_CONF`） | `docker compose restart <服务名>` |

**调中转限速**：改 `.env` 的 `RELAY_RATE_BYTES_PER_SECOND`、`RELAY_RATE_BURST_BYTES`，`docker compose up -d relay`，会断开所有中转连接（客户端自动重连）。

**接入 FCM 推送**：服务账号 JSON 放到 `secrets/fcm.json`（`chmod 644`，容器内是 uid 65532），`.env` 设 `FCM_SERVICE_ACCOUNT_FILE=/secrets/fcm.json`，`docker compose up -d server`。

**接入 APNs 推送（iPhone）**：开发者网站下载的 `AuthKey_<Key ID>.p8` 放到 `secrets/`（`chmod 644`），`.env` 设
`APNS_KEY_FILE=/secrets/AuthKey_<Key ID>.p8`、`APNS_KEY_ID=<Key ID>`，`docker compose up -d server`。同一把密钥同时用于开发环境和正式环境，
按设备登记的环境分别发往 Apple 的两台主机。详见 `docs/server.md` 第 3.1 节。

**其他服务端参数**：见 `crates/ferrybeam-server/src/config.rs`，在 `docker-compose.yml` 的 `server.environment` 里加 `FERRYBEAM__<段>__<键>`。`docker compose run --rm --no-deps server --check` 打印最终配置（秘密已遮盖）。

**中转从测试证书切到正式证书**：`.env` 设 `RELAY_PROD_TLS=true`，然后 `docker compose stop relay && docker volume rm ferrybeam_relay-certs && docker compose up -d relay`。

**备份 / 恢复数据库**（运行中也可以备份）：

```sh
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'apk add -q sqlite && sqlite3 /data/ferrybeam.sqlite ".backup /backup/ferrybeam-$(date +%F-%H%M).sqlite"'

# 恢复
docker compose stop relay server
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'rm -f /data/ferrybeam.sqlite-wal /data/ferrybeam.sqlite-shm && cp /backup/<文件> /data/ferrybeam.sqlite && chown 65532:65532 /data/ferrybeam.sqlite'
docker compose up -d
```

**与同机其他服务共用 443**：edge 把不认识的 SNI 交给 `127.0.0.1:7445`，默认无人监听即断开。在检出目录之外写一份 nginx stream 配置（写法见 `edge/custom.conf`），
`.env` 设 `EDGE_CUSTOM_CONF=<路径>`，`docker compose up -d`；之后改它用 `docker compose restart edge`。
同一 IP 上的其他服务被某些网络封锁时，FerryBeam 的中转在那些网络里也会不可用。

## 4. 常见故障

| 现象 | 排查 |
|---|---|
| `relay` 反复重启 | `docker compose logs relay \| grep FATAL` |
| `relay` 显示 `unhealthy` | `docker inspect --format '{{json .State.Health}}' ferrybeam-relay-1` |
| 中转拒绝所有设备 | `server` 是否健康；改过 `RELAY_AUTH_TOKEN` 后要 `docker compose up -d` 让两边都重建 |
| 证书签不下来 | DNS 是否指向本机、443 是否放行、CAA 记录、频率限制（`docker compose logs relay api-tls`） |
| 接口请求全部 401 | 服务器或客户端时钟不准 |
| 所有用户一起被限速（429） | server 日志里的 IP 是不是都是 `172.30.0.x`：检查 Caddyfile 的 `allow` 与 `api-tls` 的地址 |
| 子网冲突 | 172.30.0.0/24 被占用；要改 compose 的 `subnet`、两个 `ipv4_address`、`FERRYBEAM__SERVER__TRUSTED_PROXIES`、Caddyfile 的 `allow` |

## 5. 本机开发

```sh
docker compose -f dev/docker-compose.yml up -d --build    # 明文的 server + relay --dev，接口 127.0.0.1:8080，中转 127.0.0.1:3340
docker compose -f dev/docker-compose.yml down -v
```
