# deploy

Docker Compose stack for the official FerryBeam services on one host: `iroh-relay` (rate-limited relay),
`ferrybeam-server` (registrations, text mailbox, push, relay admission), Caddy (TLS for the API host name), a second
Caddy serving the web version's built page (`web/dist`) and an nginx edge that shares TCP 443 between the three host
names by SNI. `dev/` holds a plain-HTTP stack for local development.

```sh
cp .env.example .env && chmod 600 .env   # fill in host names, ACME e-mail, RELAY_AUTH_TOKEN, MAX_DEVICES
# put the production web build into ../web/dist (or WEB_ROOT)
docker compose up -d --build
```

Full guide (architecture, every setting, push credentials, upgrades, backups, troubleshooting):
[docs/operations/deployment.md](../docs/operations/deployment.md).
