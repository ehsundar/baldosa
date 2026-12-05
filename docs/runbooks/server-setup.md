# Runbook · First-time server setup

Provision production from nothing. Expected time: ~1 hour. Do it once, and again whenever rebuilding the
VM (the procedure doubles as disaster recovery).

> **Human-only.** Every step marked **[human]** needs an account, a dashboard or a credential and is never
> done by automation or an agent: Hetzner, Cloudflare (DNS, R2, tunnel, R2 API tokens), Google
> Cloud, GitHub secrets and anything typed on the VM. Where a step is a CLI command (`just r2-apply`, the
> `cloudflared tunnel` commands), it runs under a human's own login (`wrangler login`, `cloudflared tunnel login`). The repository only ships the files these steps use:
> [`platform/`](../../platform/) (gateway, tunnel ingress, systemd units, secret templates, `setup.sh`,
> `deploy.sh`), [`finexito/`](../../finexito/) and the [deploy](../../.github/workflows/deploy.yml) workflow.
> Layout: [Infrastructure](../09-infrastructure.md), [ADR-0019](../adr/0019-native-processes-one-caddy-monorepo.md).

Before starting, check the files locally: `just caddy-check`, `just backup-rehearse`.

## 1. Cloudflare [human]

1. **R2 buckets** — from the CLI, not the dashboard. Every bucket and its settings are described in
   [`baldosa/infra/r2/buckets.json`](../../baldosa/infra/r2/buckets.json): `baldosa-public` (custom domain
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
   S3 keys, so this step stays in the dashboard. Type the keys straight into `/etc/baldosa/env` and
   `/etc/platform/backup.env` on the VM and save them in the password manager.
3. **Tunnel** — locally managed, from the CLI (`cloudflared tunnel login` on the zone `ehsandar.dev` first):
   ```bash
   cloudflared tunnel create hetzner
   cloudflared tunnel route dns -f hetzner ehsandar.dev
   cloudflared tunnel route dns hetzner baldosa.ehsandar.dev       # old links, redirected
   cloudflared tunnel route dns hetzner baldosa-api.ehsandar.dev   # old links, redirected
   cloudflared tunnel route dns -f hetzner www.ehsandar.dev        # redirected to the apex
   cloudflared tunnel token hetzner | ssh <server> \
     'umask 077; printf "TUNNEL_TOKEN=%s\n" "$(cat)" > /etc/cloudflared/env'
   ```
   Put the new tunnel id in [`platform/cloudflared/config.yml`](../../platform/cloudflared/config.yml)
   (every hostname → `http://127.0.0.1:8000`; the id is not secret, the token is). `route dns` refuses a
   name that already has an A/AAAA record: delete that record in the dashboard first.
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
   development) → `IDENTITY_GOOGLE__CLIENT_ID` and `IDENTITY_GOOGLE__CLIENT_SECRET` in `/etc/identity/env`.
   No JavaScript origins are needed.

## 3. Hetzner VM [human]

1. Create a server: Ubuntu 26.04 (no older than the CI runner's Ubuntu, because the binaries are built
   there), CX22-class (x86_64), your SSH key, in a nearby location.
2. Create a **Cloud Firewall**: inbound TCP 22 (ideally from your IPs) and UDP 51820 (personal VPN, optional —
   see [`platform/vpn/`](../../platform/vpn/README.md)); nothing else, the tunnel dials out. Attach it.
3. Log in as root; set `PasswordAuthentication no` in `/etc/ssh/sshd_config`, restart `ssh`. Enable
   unattended upgrades:
   ```bash
   apt install unattended-upgrades && dpkg-reconfigure -plow unattended-upgrades
   ```
4. Install Docker Engine + Compose plugin (official apt repository) — only Finexito's containers use it.
5. Copy the repository's platform files to the VM and run the set-up (idempotent):
   ```bash
   # from a laptop, in a checkout
   ssh <server> mkdir -p /opt/platform/src && rsync -az platform finexito landing <server>:/opt/platform/src/
   ssh <server> /opt/platform/src/platform/setup.sh
   ```
   It installs Caddy, cloudflared, rclone and PostgreSQL 17 (roles and databases; container/VPN passwords in
   `/root/platform-db-credentials`), creates the service users and directories, closes HTTP(S) in ufw,
   installs the gateway, tunnel and units, and writes **templates** of the secret files it does not find.
6. Fill in the secret files (mode 600; templates in [`platform/env/`](../../platform/env/)):
   `/etc/identity/env` (Google client, `identity keygen` signing key — run the binary from the first release,
   or `cargo run -- keygen` in `identity/` — and a service secret from `openssl rand -hex 32`),
   `/etc/baldosa/env` (the same service secret, R2 keys, admin emails), `/etc/cloudflared/env` (§1.3),
   `/etc/platform/backup.env`, `/opt/finexito/.env` (its `FINEXITO_DB_PASSWORD` from
   `/root/platform-db-credentials`). Never set `BALDOSA_DEV_AUTH` or `IDENTITY_DEV_AUTH`. Copy them into the
   password manager. Then `platform config /opt/platform/src` (starts cloudflared and Finexito).
7. Record the host key for CI: `ssh-keyscan -t ed25519 <server-ip>` (compare its fingerprint with the
   Hetzner console) → `SSH_KNOWN_HOSTS`.
8. Run the **deploy** workflow (§4, then `just deploy`): it releases identity, baldosa-api, the web app and
   the landing page and runs the smoke test.
9. Run one backup by hand so the bucket and token are proven before the first night:
   `systemctl start platform-backup && journalctl -u platform-backup -n 20`.

## 4. GitHub [human]

Create an environment named `production` (Settings → Environments; optionally require a reviewer) with secrets:
`SSH_HOST`, `SSH_USER` (today `root`: `platform/deploy.sh` needs root; a `deploy` user with a narrow sudo rule
is a follow-up), `SSH_DEPLOY_KEY` (a dedicated key, its public half in that user's `authorized_keys`),
`SSH_KNOWN_HOSTS`. No Cloudflare or registry token is needed in CI. The optional environment variable
`PLATFORM_URL` overrides `https://ehsandar.dev` for the public check.

## 5. Final checks [human]

- [ ] `platform smoke` on the VM passes; `https://ehsandar.dev/baldosa/` loads the app;
      `https://baldosa.ehsandar.dev/@1,2` redirects to `/baldosa/@1,2`.
- [ ] Sign-in works (Google, through `/auth/login?app=baldosa`); your account is admin.
- [ ] `https://baldosa-cdn.ehsandar.dev/world.json` is served; an uploaded picture lands in `baldosa-private/incoming/`, is processed, and its variants appear under `baldosa-public/i/…`.
- [ ] `systemctl stop baldosa-api`: the wall still loads and browses (read-only); start it again.
- [ ] `nmap` from outside shows only TCP 22 open (UDP 51820 shows `open|filtered` if the VPN is set up).
- [ ] The next day `journalctl -u platform-backup` shows a successful run and the dumps are in
      `baldosa-backups`; then run the restore rehearsal ([backup & restore](backup-restore.md)).
- [ ] External uptime check on `/baldosa/api/readyz` configured.

## 6. Maintenance

- **Caddy** and **cloudflared** come from their apt repositories and update with unattended upgrades only if
  those origins are allowed; otherwise `apt upgrade caddy cloudflared` deliberately, then `platform smoke`.
- **Secrets**: rotation steps are in the [platform runbook §4](platform.md#4-rotating-secrets).
