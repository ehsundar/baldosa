# Runbook · First-time server setup

Provision production from nothing. Expected time: ~1 hour. Do it once, and again whenever rebuilding the
VM (the procedure doubles as disaster recovery).

> **Human-only.** Every step marked **[human]** needs an account, a dashboard or a credential and is never
> done by automation or an agent: Hetzner, Cloudflare (DNS, R2, tunnel, R2 API tokens), Google
> Cloud, GitHub secrets and anything typed on the VM. Where a step is a CLI command (`just r2-apply`, the
> `cloudflared tunnel` commands), it runs under a human's own login (`wrangler login`, `cloudflared tunnel login`). The repository only ships the files these steps use:
> [`infra/docker-compose.yml`](../../infra/docker-compose.yml),
> [`infra/.env.production.example`](../../infra/.env.production.example),
> [`infra/cloudflared/config.yml`](../../infra/cloudflared/config.yml),
> [`infra/backup/`](../../infra/backup/), [`infra/web/`](../../infra/web/) and the
> [deploy](../../.github/workflows/deploy.yml) workflow.

Before starting, check the files locally: `just docker-build`, `just prod-config`, `just backup-rehearse`.

> **Platform layout.** The VM runs the platform stack (`/opt/platform`: Caddy gateway, identity service,
> tunnel, backups), Baldosa (`/opt/baldosa`) and PostgreSQL on the host. After the VM, Docker and the
> Cloudflare/Google items below exist, [`infra/platform/bootstrap.sh`](../../infra/platform/bootstrap.sh)
> does the rest on the VM (database setup, `.env` files, first start); see the [platform runbook](platform.md).
> Where this page names `/opt/baldosa/.env` for the tunnel token or backup keys, they now go in `/opt/platform/.env`.

## 1. Cloudflare [human]

1. **R2 buckets** — from the CLI, not the dashboard. Every bucket and its settings are described in
   [`infra/r2/buckets.json`](../../infra/r2/buckets.json): `baldosa-public` (custom domain
   `baldosa-cdn.ehsandar.dev`, `r2.dev` disabled, CORS `GET`/`HEAD` from the web origins), `baldosa-private`
   (CORS `PUT` with `Content-Type`; `incoming/` expires after 1 day) and `baldosa-backups` (expire after
   400 days; bucket lock on `pg/` for 28 days, shorter than `BACKUP_KEEP_DAILY`, or pruning fails).
   ```bash
   wrangler login            # once per machine
   just r2-apply --dry-run   # review the wrangler commands
   just r2-apply             # idempotent: creates missing buckets, re-asserts every rule
   ```
   To change a rule, edit `buckets.json` and run `just r2-apply` again.
2. **R2 API tokens** (R2 → Manage API tokens):
   - `baldosa-api`: Object Read & Write, scoped to `baldosa-public` and `baldosa-private` only
     → `BALDOSA_STORAGE__ACCESS_KEY_ID` / `BALDOSA_STORAGE__SECRET_ACCESS_KEY`.
   - `baldosa-backup`: Object Read & Write, scoped to `baldosa-backups` only (it lists, reads, writes and
     deletes dumps there: backup, restore, prune) → `R2_BACKUP_ACCESS_KEY_ID` / `R2_BACKUP_SECRET_ACCESS_KEY`.
   The S3 endpoint for both is `https://<account_id>.r2.cloudflarestorage.com`. Wrangler cannot create these
   S3 keys, so this step stays in the dashboard. Type the keys straight into `/opt/baldosa/.env` on the VM
   and save them in the password manager.
3. **Tunnel** — locally managed, from the CLI (`cloudflared tunnel login` on the zone `ehsandar.dev` first):
   ```bash
   cloudflared tunnel create baldosa-hetzner
   cloudflared tunnel route dns -f baldosa-hetzner ehsandar.dev
   cloudflared tunnel route dns baldosa-hetzner baldosa.ehsandar.dev       # old links, redirected
   cloudflared tunnel route dns baldosa-hetzner baldosa-api.ehsandar.dev   # old links, redirected
   cloudflared tunnel token baldosa-hetzner | ssh <server> \
     'printf "CLOUDFLARE_TUNNEL_TOKEN=%s\n" "$(cat)" >> /opt/platform/.env'
   ```
   Put the new tunnel id in [`infra/platform/cloudflared/config.yml`](../../infra/platform/cloudflared/config.yml)
   (every hostname → `http://caddy:80`; the id is not secret, the token is).
4. **Web app** — no Cloudflare product to create: the gateway serves it at `https://ehsandar.dev/baldosa/`.
   Cloudflare caches the hashed `/baldosa/assets/` files by their `Cache-Control`; no cache rule is needed.
5. **Cache rule** for `baldosa-cdn.ehsandar.dev`: eligible for cache, respect origin `Cache-Control`, do not cache 404.
   From M4: create an API token with *Zone → Cache Purge* only, for the publisher (`BALDOSA_CLOUDFLARE__PURGE_TOKEN`).

## 2. Google Cloud [human] (needed from M2)

1. Create project `baldosa`.
2. OAuth consent screen: External, app name *Baldosa*, mode *Testing*, add test users (friends' emails) — or publish
   when ready (basic scopes `openid email profile` need no verification).
3. Credentials → OAuth client id → **Web** (used by the identity service for every app): authorised redirect
   URI `https://ehsandar.dev/auth/google/callback` (and `http://localhost:8000/auth/google/callback` for local
   development) → `IDENTITY_GOOGLE__CLIENT_ID` and `IDENTITY_GOOGLE__CLIENT_SECRET` in `/opt/platform/.env`.
   No JavaScript origins are needed.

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
6. Set up PostgreSQL on the host, the `.env` files and both stacks with the bootstrap script (from a copy
   of the repository on the VM; it builds the images there the first time):
   ```bash
   git clone https://github.com/<owner>/baldosa.git ~/baldosa && cd ~/baldosa
   sudo GOOGLE_CLIENT_ID=… GOOGLE_CLIENT_SECRET=… infra/platform/bootstrap.sh --finexito-container <name>
   ```
   It writes `/opt/platform/.env` and `/opt/baldosa/.env` (mode 600) from generated secrets, the database
   passwords in `/root/platform-db-credentials` and the values of an existing `/opt/baldosa/.env`. Fill in
   anything still empty (R2 keys, tunnel token on a fresh VM), then `docker compose up -d` in both
   directories. Never set `BALDOSA_DEV_AUTH` or `IDENTITY_DEV_AUTH`. Copy both `.env` files into the password manager.
7. No registry login is kept on the VM: the **deploy** workflow logs it in to ghcr.io with the job's
   short-lived `GITHUB_TOKEN` (`packages: read`) for the pull and logs out again.
8. Verify through the gateway: `https://ehsandar.dev/auth/readyz`, `https://ehsandar.dev/baldosa/api/readyz`.
9. Run one backup by hand so the bucket and token are proven before the first night:
    ```bash
    cd /opt/platform && docker compose run --rm backup backup && docker compose run --rm backup list
    ```
10. Record the host key for CI: `ssh-keyscan -t ed25519 <server-ip>` (compare its fingerprint with the
    Hetzner console) → `SSH_KNOWN_HOSTS`.

## 4. GitHub [human]

Create an environment named `production` (Settings → Environments; optionally require a reviewer) with secrets:
`SSH_HOST`, `SSH_USER=deploy`, `SSH_DEPLOY_KEY` (a dedicated key, its public half in `deploy`'s
`authorized_keys`), `SSH_KNOWN_HOSTS`. No Cloudflare token is needed in CI. The optional environment
variable `PLATFORM_URL` overrides `https://ehsandar.dev` for the smoke test. GHCR needs no secret (the
workflow uses `GITHUB_TOKEN` with `packages: write`).

## 5. Final checks [human]

- [ ] `https://ehsandar.dev/baldosa/` loads the app; `https://baldosa.ehsandar.dev/@1,2` redirects to `/baldosa/@1,2`.
- [ ] Sign-in works (Google, through `/auth/login?app=baldosa`); your account is admin.
- [ ] `https://baldosa-cdn.ehsandar.dev/world.json` is served; an uploaded picture lands in `baldosa-private/incoming/`, is processed, and its variants appear under `baldosa-public/i/…` (from M3).
- [ ] Stop the API container: the wall still loads and browses (read-only).
- [ ] `nmap` from outside shows only TCP 22 open (UDP 51820 shows `open|filtered` if the VPN is set up).
- [ ] `docker compose ps` shows `backup` healthy the next day and last night's dump is in `baldosa-backups`;
      then run the restore rehearsal ([backup & restore](backup-restore.md)).
- [ ] External uptime check on `/healthz` configured.

## 6. Maintenance

- **cloudflared** and **caddy** are pinned in `infra/platform/docker-compose.yml`; bump deliberately and deploy.
- **Rotate the tunnel token**: Zero Trust → Tunnels → `baldosa-hetzner` → refresh token; update
  `/opt/platform/.env`; `docker compose up -d cloudflared` there.
- **Rotate R2 keys**: update the `.env` and `docker compose up -d`.
- **Rotate a database password**: `sudo infra/postgres/setup-host.sh --rotate baldosa` (new URL in
  `/root/platform-db-credentials`), put it in the app's `.env`, `docker compose up -d`.
