# Runbook · First-time server setup

Provision production from nothing. Expected time: ~1 hour. Do it once, and again whenever rebuilding the
VM (the procedure doubles as disaster recovery).

> **Human-only.** Every step marked **[human]** needs an account, a dashboard or a credential and is never
> done by automation or an agent: Hetzner, Cloudflare (DNS, R2, tunnel, static hosting, API tokens), Google
> Cloud, GitHub secrets and anything typed on the VM. The repository only ships the files these steps use:
> [`infra/docker-compose.yml`](../../infra/docker-compose.yml),
> [`infra/.env.production.example`](../../infra/.env.production.example),
> [`infra/cloudflared/config.yml`](../../infra/cloudflared/config.yml),
> [`infra/backup/`](../../infra/backup/), [`infra/web/wrangler.jsonc`](../../infra/web/wrangler.jsonc) and the
> [deploy](../../.github/workflows/deploy.yml) / [web-deploy](../../.github/workflows/web-deploy.yml) workflows.

Before starting, check the files locally: `just docker-build`, `just prod-config`, `just backup-rehearse`.

## 1. Cloudflare [human]

1. **R2 buckets** (Dashboard → R2):
   - `baldosa-public` — public access via **custom domain** `baldosa-cdn.ehsandar.dev` (disable the `r2.dev` URL).
     CORS policy: allow `GET`, `HEAD` from `https://baldosa.ehsandar.dev` and `http://localhost:5173`.
   - `baldosa-private` — **private**, no public access. Holds uploads (`incoming/`) and originals (`originals/`).
     Lifecycle rule: delete objects under `incoming/` after 1 day.
     CORS policy: allow `PUT` from `https://baldosa.ehsandar.dev` and `http://localhost:5173`, header `Content-Type`.
   - `baldosa-backups` — **private**, no public access. Add a lifecycle rule deleting objects older than 400 days
     (a safety net; the backup container prunes to 30 daily + 12 monthly itself), and a bucket lock rule on
     prefix `pg/` retaining objects for 28 days (shorter than `BACKUP_KEEP_DAILY`, or pruning fails), so a
     leaked backup token cannot delete recent dumps.
2. **R2 API tokens** (R2 → Manage API tokens):
   - `baldosa-api`: Object Read & Write, scoped to `baldosa-public` and `baldosa-private` only
     → `BALDOSA_STORAGE__ACCESS_KEY_ID` / `BALDOSA_STORAGE__SECRET_ACCESS_KEY`.
   - `baldosa-backup`: Object Read & Write, scoped to `baldosa-backups` only (it lists, reads, writes and
     deletes dumps there: backup, restore, prune) → `R2_BACKUP_ACCESS_KEY_ID` / `R2_BACKUP_SECRET_ACCESS_KEY`.
   The S3 endpoint for both is `https://<account_id>.r2.cloudflarestorage.com`. Save everything into the
   password manager.
3. **Tunnel** (Zero Trust → Networks → Tunnels → Create, type *cloudflared*):
   - Name: `baldosa-hetzner`. Copy the **tunnel token** → `CLOUDFLARE_TUNNEL_TOKEN`.
   - Public hostname: `baldosa-api.ehsandar.dev` → service `http://api:8080`, exactly as recorded in
     `infra/cloudflared/config.yml` (keep the two in step; that file also describes the locally managed alternative).
4. **Static hosting** for the web app: nothing to create by hand — the first **web-deploy** run creates the
   Workers static-assets project `baldosa-web` with custom domain `baldosa.ehsandar.dev` and SPA fallback
   (from `infra/web/wrangler.jsonc`). Check afterwards that the domain is attached.
5. **Cache rule** for `baldosa-cdn.ehsandar.dev`: eligible for cache, respect origin `Cache-Control`, do not cache 404.
   From M4: create an API token with *Zone → Cache Purge* only, for the publisher (`BALDOSA_CLOUDFLARE__PURGE_TOKEN`).
6. **API token for CI** (`CLOUDFLARE_API_TOKEN`): *Account → Workers Scripts: Edit* on the account and
   *Zone → Workers Routes: Edit* on `ehsandar.dev` (enough for `wrangler deploy` with a custom domain). Note the
   account id (`CLOUDFLARE_ACCOUNT_ID`).

## 2. Google Cloud [human] (needed from M2)

1. Create project `baldosa`.
2. OAuth consent screen: External, app name *Baldosa*, mode *Testing*, add test users (friends' emails) — or publish
   when ready (basic scopes `openid email profile` need no verification).
3. Credentials → OAuth client id → **Web**: authorised JavaScript origins `https://baldosa.ehsandar.dev`,
   `http://localhost:5173` → `BALDOSA_AUTH__GOOGLE_WEB_CLIENT_ID` (the iOS client id, later, goes in
   `BALDOSA_AUTH__GOOGLE_CLIENT_IDS`).

## 3. Hetzner VM [human]

1. Create a server: Ubuntu 24.04, CX22-class (x86_64; the images are built for `linux/amd64`), your SSH key,
   in a nearby location.
2. Create a **Cloud Firewall**: inbound TCP 22 (ideally from your IPs) and UDP 51820 (personal VPN, optional —
   see [`infra/vpn/`](../../infra/vpn/README.md)); attach it to the server.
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
7. Copy `infra/docker-compose.yml` to `/opt/baldosa/` (later deploys copy it automatically) and create
   `/opt/baldosa/.env` from `infra/.env.production.example`, replacing every placeholder
   (`OWNER`, `ACCOUNT_ID`, `CHANGE_ME…`); `POSTGRES_PASSWORD` must be URL-safe (`openssl rand -hex 32`).
   ```bash
   chmod 600 /opt/baldosa/.env && cd /opt/baldosa && docker compose config --quiet
   ```
   Never set `BALDOSA_DEV_AUTH`. Copy the finished `.env` into the password manager.
8. If the GHCR packages are private, log in with a read-only token (`read:packages`):
   `docker login ghcr.io -u <github-user>`. (Images exist after the first **deploy** run with *deploy*
   unticked, or the first tag.)
9. Start:
   ```bash
   cd /opt/baldosa && docker compose pull && docker compose up -d && docker compose ps
   ```
   All four services should become `healthy`.
10. Verify `https://baldosa-api.ehsandar.dev/readyz` returns 200.
11. Run one backup by hand so the bucket and token are proven before the first night:
    ```bash
    docker compose run --rm backup backup && docker compose run --rm backup list
    ```
12. Record the host key for CI: `ssh-keyscan -t ed25519 <server-ip>` (compare its fingerprint with the
    Hetzner console) → `SSH_KNOWN_HOSTS`.

## 4. GitHub [human]

Create an environment named `production` (Settings → Environments; optionally require a reviewer) with secrets:
`SSH_HOST`, `SSH_USER=deploy`, `SSH_DEPLOY_KEY` (a dedicated key, its public half in `deploy`'s
`authorized_keys`), `SSH_KNOWN_HOSTS`, `CLOUDFLARE_API_TOKEN`, `CLOUDFLARE_ACCOUNT_ID`. Optional environment
variables `API_BASE_URL` / `CDN_BASE_URL` override the default production URLs. GHCR needs no secret (the
workflow uses `GITHUB_TOKEN` with `packages: write`).

## 5. Final checks [human]

- [ ] `https://baldosa.ehsandar.dev` loads the app.
- [ ] Sign-in works; your account is admin (from M2).
- [ ] `https://baldosa-cdn.ehsandar.dev/world.json` is served; an uploaded picture lands in `baldosa-private/incoming/`, is processed, and its variants appear under `baldosa-public/i/…` (from M3).
- [ ] Stop the API container: the wall still loads and browses (read-only).
- [ ] `nmap` from outside shows only TCP 22 open (UDP 51820 shows `open|filtered` if the VPN is set up).
- [ ] `docker compose ps` shows `backup` healthy the next day and last night's dump is in `baldosa-backups`;
      then run the restore rehearsal ([backup & restore](backup-restore.md)).
- [ ] External uptime check on `/healthz` configured.

## 6. Maintenance

- **cloudflared** is pinned in `infra/docker-compose.yml`; bump the tag deliberately (release notes) and deploy.
- **Rotate the tunnel token**: Zero Trust → Tunnels → `baldosa-hetzner` → refresh token; update `.env`;
  `docker compose up -d cloudflared`.
- **Rotate R2 keys / Postgres password**: update `.env` and `docker compose up -d` (for the Postgres password,
  first `ALTER ROLE baldosa PASSWORD '…'` inside the database: the variable only applies to a fresh volume).
