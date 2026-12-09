# Runbook · Platform

The platform is what every app on `ehsandar.dev` shares: the tunnel, the Caddy gateway, the identity
service, PostgreSQL on the host and the backups ([ADR-0016](../adr/0016-platform-identity-service-and-gateway.md),
[ADR-0017](../adr/0017-single-origin-path-routing.md), [ADR-0018](../adr/0018-shared-host-postgresql.md),
[ADR-0019](../adr/0019-native-processes-one-caddy-monorepo.md), [Infrastructure](../09-infrastructure.md),
[Identity & gateway](../16-identity.md)).

| Where (on the VM) | What |
|---|---|
| `/opt/platform/src` | The deployed `platform/` and `landing/`; `platform` = `platform/deploy.sh` |
| `/etc/caddy/`, `/etc/cloudflared/config.yml`, `/etc/systemd/system/*.service` | Installed by `platform config` |
| `/etc/identity/env`, `/etc/baldosa/env`, `/etc/cloudflared/env`, `/etc/platform/backup.env` | Secrets, mode 600 |
| `/opt/identity`, `/opt/baldosa`, `/srv/www/{baldosa,landing}` | Releases and `current` |
| host PostgreSQL 17 | `identity`, `baldosa`, `finexito`, `cms` and their `_staging` copies (Finexito's is the rewrite's, docs/17-finexito.md); container/VPN passwords in `/root/platform-db-credentials` |

## 1. A new VM

[Server setup](server-setup.md) walks through it: create the VM, `platform/setup.sh`, fill in the secret
files, point DNS at the tunnel, run the deploy workflow.

## 2. Day to day

| Task | Command (on the VM) |
|---|---|
| What runs | `platform status` (or `just vm-status` from a laptop) |
| Check every route | `platform smoke` |
| Logs | `journalctl -u baldosa-api -u identity -f`; `journalctl -u caddy -u cloudflared` |
| Restart a service | `systemctl restart baldosa-api` (or `identity`, `caddy`, `cloudflared`) |
| Suspend / restore a person everywhere | Admin site → Platform → People ([Admin site](../19-admin.md)), or `platform run identity suspend someone@example.com` (`restore`) |
| Give someone a role | Admin site → Platform → People → **Grant a role** (within your own access), or `platform run identity grant someone@example.com cms.editor` |
| Baldosa admin | `platform run baldosa-api admin …` ([admin operations](admin-operations.md)) |
| Who signed in | `sudo -u postgres psql identity -c "SELECT at, app_id, provider, outcome, ip FROM sign_in_events ORDER BY at DESC LIMIT 50"` |
| A database shell | `sudo -u postgres psql baldosa` (or, from the VPN, `psql -h 10.77.77.1 -U baldosa baldosa`) |
| Backups | `systemctl list-timers platform-backup.timer`; `journalctl -u platform-backup` ([backup & restore](backup-restore.md)) |

## 3. Adding an app

See [Identity §11](../16-identity.md#11-adding-an-app): register it in the identity config, give it a database
(`sudo platform/postgres/setup-host.sh --databases "<id>"`), run it on loopback (a systemd unit in
`platform/systemd/` with an OS user named like its role, or containers publishing on `127.0.0.1`), add its
path rules to `platform/caddy/Caddyfile`, its release to `platform/deploy.sh` and `deploy.yml`, and deploy.
Its admin section appears on the admin site by itself once it serves `GET /v1/admin`
([Admin site §4](../19-admin.md#4-adding-admin-to-an-app-the-kit)); removing the app's `[apps.<id>]` block
removes it there.

## 4. Rotating secrets

| Secret | How |
|---|---|
| Signing key | [Identity §7](../16-identity.md#7-signing-keys) |
| Service secret of an app | New `openssl rand -hex 32` in `/etc/identity/env` (`IDENTITY_APPS__BALDOSA__SERVICE_SECRET`) and `/etc/baldosa/env` (`BALDOSA_AUTH__SERVICE_SECRET`); `systemctl restart identity baldosa-api` |
| Google client secret | Google Cloud console → new secret → `/etc/identity/env` → `systemctl restart identity` |
| Tunnel token | Zero Trust → Networks → Tunnels → `hetzner` → refresh → `/etc/cloudflared/env` → `systemctl restart cloudflared` |
| R2 keys | `/etc/baldosa/env` or `/etc/platform/backup.env`; `systemctl restart baldosa-api` (the backup reads its file at each run) |
| Database password (containers, VPN) | `sudo platform/postgres/setup-host.sh --rotate <role>`, then the app's `.env`. Native services have none (peer) |

## 5. One-off: CRM → CMS switch-over

The content service was renamed from `crm` to `cms` ([decision log](../decision-log.md), 2026-12-09). Done on
2026-12-09; kept for the record. There are no real users and the content is only the
showcase seed, so nothing is migrated: the new service starts empty and is seeded again.

1. **Before pushing**, on the VM, give the CMS its database (idempotent; the old checkout's script takes any
   name): `sudo /opt/platform/src/platform/postgres/setup-host.sh --databases cms`, then stop the old
   service, which holds port 8084 that `cms.service` needs: `systemctl disable --now crm.service`.
2. Edit `/etc/platform/backup.env`: `BACKUP_DATABASES="identity baldosa finexito cms"`.
3. Push `main` and let `deploy` run. Its `platform config` step creates the `cms` user,
   `/opt/cms/releases`, installs `cms.service` and the new Caddyfile (`/cms/`, `cms_pages`); the releases put
   `cms-api` and `cms-web` in place, and identity's migration `0004_cms_roles.sql` renames granted `crm.*`
   roles to `cms.*`. `platform smoke` must pass `/cms/api/healthz` and `/cms/`.
4. Seed the content: `platform run cms-api seed` (the VM's `just cms-seed`), then check a page, e.g.
   `/baldosa/pages/…`.
5. Retire the old service and its leftovers (`platform config` never removes units):
   ```sh
   rm /etc/systemd/system/crm.service; systemctl daemon-reload   # stopped in step 1
   for n in crm crm_staging; do sudo -u postgres dropdb --if-exists $n; sudo -u postgres dropuser --if-exists $n; done
   rm -rf /opt/crm /srv/www/crm /etc/crm
   userdel crm
   ```
6. Check `platform status` lists `cms-api` and no `crm`, and that the next `platform-backup` run dumps `cms`.
