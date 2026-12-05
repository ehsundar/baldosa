# Runbook · Platform

The platform is what every app on `ehsandar.dev` shares: the tunnel, the Caddy gateway, the identity
service, PostgreSQL on the host and the backups ([ADR-0016](../adr/0016-platform-identity-service-and-gateway.md),
[ADR-0017](../adr/0017-single-origin-path-routing.md), [ADR-0018](../adr/0018-shared-host-postgresql.md),
[ADR-0019](../adr/0019-native-processes-one-caddy-monorepo.md), [Infrastructure](../09-infrastructure.md),
[Identity & gateway](../16-identity.md)).

| Where (on the VM) | What |
|---|---|
| `/opt/platform/src` | The deployed `platform/`, `finexito/`, `landing/`; `platform` = `platform/deploy.sh` |
| `/etc/caddy/`, `/etc/cloudflared/config.yml`, `/etc/systemd/system/*.service` | Installed by `platform config` |
| `/etc/identity/env`, `/etc/baldosa/env`, `/etc/cloudflared/env`, `/etc/platform/backup.env` | Secrets, mode 600 |
| `/opt/identity`, `/opt/baldosa`, `/srv/www/{baldosa,landing}` | Releases and `current` |
| `/opt/finexito` | Finexito's `compose.yml` and `.env` |
| host PostgreSQL 17 | `identity`, `baldosa`, `finexito` and their `_staging` copies; container/VPN passwords in `/root/platform-db-credentials` |

## 1. A new VM

[Server setup](server-setup.md) walks through it: create the VM, `platform/setup.sh`, fill in the secret
files, point DNS at the tunnel, run the deploy workflow.

## 2. Day to day

| Task | Command (on the VM) |
|---|---|
| What runs | `platform status` (or `just vm-status` from a laptop) |
| Check every route | `platform smoke` |
| Logs | `journalctl -u baldosa-api -u identity -f`; `journalctl -u caddy -u cloudflared`; Finexito: `cd /opt/finexito && docker compose logs -f backend` |
| Restart a service | `systemctl restart baldosa-api` (or `identity`, `caddy`, `cloudflared`) |
| Suspend / restore a person everywhere | `platform run identity suspend someone@example.com` (`restore`) |
| Baldosa admin | `platform run baldosa-api admin …` ([admin operations](admin-operations.md)) |
| Who signed in | `sudo -u postgres psql identity -c "SELECT at, app_id, provider, outcome, ip FROM sign_in_events ORDER BY at DESC LIMIT 50"` |
| A database shell | `sudo -u postgres psql baldosa` (or, from the VPN, `psql -h 10.77.77.1 -U baldosa baldosa`) |
| Backups | `systemctl list-timers platform-backup.timer`; `journalctl -u platform-backup` ([backup & restore](backup-restore.md)) |

## 3. Adding an app

See [Identity §11](../16-identity.md#11-adding-an-app): register it in the identity config, give it a database
(`sudo platform/postgres/setup-host.sh --databases "<id>"`), run it on loopback (a systemd unit in
`platform/systemd/` with an OS user named like its role, or containers publishing on `127.0.0.1`), add its
path rules to `platform/caddy/Caddyfile`, its release to `platform/deploy.sh` and `deploy.yml`, and deploy.

## 4. Rotating secrets

| Secret | How |
|---|---|
| Signing key | [Identity §7](../16-identity.md#7-signing-keys) |
| Service secret of an app | New `openssl rand -hex 32` in `/etc/identity/env` (`IDENTITY_APPS__BALDOSA__SERVICE_SECRET`) and `/etc/baldosa/env` (`BALDOSA_AUTH__SERVICE_SECRET`); `systemctl restart identity baldosa-api` |
| Google client secret | Google Cloud console → new secret → `/etc/identity/env` → `systemctl restart identity` |
| Tunnel token | Zero Trust → Networks → Tunnels → `hetzner` → refresh → `/etc/cloudflared/env` → `systemctl restart cloudflared` |
| R2 keys | `/etc/baldosa/env` or `/etc/platform/backup.env`; `systemctl restart baldosa-api` (the backup reads its file at each run) |
| Database password (containers, VPN) | `sudo platform/postgres/setup-host.sh --rotate <role>`, then the app's `.env`. Native services have none (peer) |
