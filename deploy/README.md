# deploy

Docker Compose stack for the official FerryBeam services on one host: `iroh-relay` (rate-limited relay),
`ferrybeam-server` (registrations, text mailbox, push, relay admission), Caddy (TLS for the API host name) and an nginx
edge that shares TCP 443 between the two host names by SNI. The web version is not part of the stack: it is hosted on
Cloudflare (`web-cloudflare/`). `dev/` holds a plain-HTTP stack for local development.

```sh
cp .env.example .env && chmod 600 .env   # fill in host names, ACME e-mail, RELAY_AUTH_TOKEN, MAX_DEVICES
docker compose up -d --build
```

Full guide (architecture, every setting, push credentials, upgrades, backups, troubleshooting):
[docs/operations/deployment.md](../docs/operations/deployment.md).
