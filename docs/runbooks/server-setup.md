# Runbook · First-time server setup

Provision production from nothing. Expected time: ~1 hour. Do it once in M1, and again whenever
rebuilding the VM (the procedure doubles as disaster recovery).

## 1. Cloudflare

1. **R2 buckets** (Dashboard → R2):
   - `baldosa-public` — public access via **custom domain** `baldosa-cdn.ehsandar.dev` (disable the `r2.dev` URL).
     CORS policy: allow `GET`, `HEAD` from `https://baldosa.ehsandar.dev` and `http://localhost:5173`.
   - `baldosa-private` — **private**, no public access. Holds uploads (`incoming/`) and originals (`originals/`).
     Lifecycle rule: delete objects under `incoming/` after 1 day.
     CORS policy: allow `PUT` from `https://baldosa.ehsandar.dev` and `http://localhost:5173`, header `Content-Type`.
   - `baldosa-backups` — **private**, no public access. Add a lifecycle rule deleting objects older than 400 days.
2. **R2 API tokens** (R2 → Manage API tokens):
   - `baldosa-api`: Object Read & Write, scoped to `baldosa-public` and `baldosa-private` only.
   - `baldosa-backup`: Object Read & Write, scoped to `baldosa-backups` only.
   Save the access key id / secret into a password manager.
3. **Tunnel** (Zero Trust → Networks → Tunnels → Create, type *cloudflared*):
   - Name: `baldosa-hetzner`. Copy the **tunnel token**.
   - Public hostname: `baldosa-api.ehsandar.dev` → service `http://api:8080`.
4. **Static hosting** for the web app: create a Workers static-assets project (or Pages project) named
   `baldosa-web`, custom domain `baldosa.ehsandar.dev`. Configure SPA fallback to `index.html`.
5. **Cache rule** for `baldosa-cdn.ehsandar.dev`: eligible for cache, respect origin `Cache-Control`, do not cache 404.
   Create an API token with *Zone → Cache Purge* only, for the publisher (`CLOUDFLARE_PURGE_TOKEN`).
6. **API token for CI**: permission to deploy the static project only.

## 2. Google Cloud

1. Create project `baldosa`.
2. OAuth consent screen: External, app name *Baldosa*, mode *Testing*, add test users (friends' emails) — or publish
   when ready (basic scopes `openid email profile` need no verification).
3. Credentials → OAuth client id → **Web**: authorised JavaScript origins `https://baldosa.ehsandar.dev`,
   `http://localhost:5173`.

## 3. Hetzner VM

1. Create a server: Ubuntu 24.04, CX22-class, your SSH key, in a nearby location.
2. Create a **Cloud Firewall**: inbound TCP 22 only (ideally from your IPs); attach it to the server.
3. Log in as root once, then:
   ```bash
   adduser --disabled-password deploy && usermod -aG sudo deploy
   ```
   Copy your SSH key to `deploy`, set `PasswordAuthentication no` and `PermitRootLogin no` in
   `/etc/ssh/sshd_config`, restart `ssh`.
4. Install Docker Engine + Compose plugin (official apt repository) and add `deploy` to the `docker` group.
5. Enable unattended upgrades:
   ```bash
   sudo apt install unattended-upgrades && sudo dpkg-reconfigure -plow unattended-upgrades
   ```
6. Create the app directory:
   ```bash
   sudo mkdir -p /opt/baldosa && sudo chown deploy: /opt/baldosa
   ```
7. Copy `infra/docker-compose.yml` to `/opt/baldosa/` and create `/opt/baldosa/.env` from
   `infra/.env.example` with real values (`chmod 600 .env`).
8. Log in to GHCR with a read-only token if the image is private.
9. Start:
   ```bash
   cd /opt/baldosa && docker compose up -d
   ```
10. Verify `https://baldosa-api.ehsandar.dev/readyz` returns 200.

## 4. GitHub

Add Actions secrets: `SSH_HOST`, `SSH_USER=deploy`, `SSH_DEPLOY_KEY` (a dedicated key, added to
`deploy`'s `authorized_keys`), `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`.

## 5. Final checks

- [ ] `https://baldosa.ehsandar.dev` loads the app.
- [ ] Sign-in works; your account is admin.
- [ ] `https://baldosa-cdn.ehsandar.dev/world.json` is served; an uploaded picture lands in `baldosa-private/incoming/`, is processed, and its variants appear under `baldosa-public/i/…`.
- [ ] Stop the API container: the wall still loads and browses (read-only).
- [ ] `nmap` from outside shows only port 22 open.
- [ ] First backup appears in `baldosa-backups` the next morning; then run the restore rehearsal.
- [ ] External uptime check on `/healthz` configured.
