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
| `/etc/identity/env`, `/etc/baldosa/env`, `/etc/store/env`, `/etc/cloudflared/env`, `/etc/platform/backup.env` | Secrets, mode 600 |
| `/opt/{identity,baldosa,finexito,cms,store}`, `/srv/www/{baldosa,finexito,cms,store,admin,landing}` | Releases and `current` |
| host PostgreSQL 17 | `identity`, `baldosa`, `finexito`, `cms`, `store` and their `_staging` copies (Finexito's is the rewrite's, docs/17-finexito.md); container/VPN passwords in `/root/platform-db-credentials` |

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
| Store ↔ Baldosa secret | New `openssl rand -hex 32` in `/etc/store/env` (`STORE_SUBSCRIBERS__BALDOSA__SECRET`) and `/etc/baldosa/env` (`BALDOSA_STORE__SECRET`); `systemctl restart store baldosa-api` |
| Stripe keys | Stripe dashboard → new restricted key / roll the webhook signing secret → `/etc/store/env` (`STORE_STRIPE__SECRET_KEY`, `STORE_STRIPE__WEBHOOK_SECRET`) → `systemctl restart store` |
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

## 6. One-off: the store's first deploy

The store ([Store](../20-store.md)) is a new native service. Pushing `main` before any of this is safe:
`deploy` builds and checks the store but releases it only when the repository variable
`STORE_ENABLED` is `true` (Settings → Secrets and variables → Actions → Variables), and the smoke tests skip
`/store` until it has a release. Baldosa runs with the store link off while `BALDOSA_STORE__SECRET` is empty
(and logs, never crashes, on a weak one). To switch the store on:

1. On the VM, give it its database (idempotent): `sudo /opt/platform/src/platform/postgres/setup-host.sh
   --databases store`.
2. Edit `/etc/platform/backup.env`: `BACKUP_DATABASES="identity baldosa finexito cms store"`.
3. Create `/etc/store/env` (mode 600) from [`platform/env/store.env.example`](../../platform/env/store.env.example):
   Stripe keys (without them the store runs with payments off: production refuses the dev provider, and the
   admin Store overview says so) and the
   Baldosa secret, which also goes in `/etc/baldosa/env` as `BALDOSA_STORE__SECRET`. In Stripe, add the
   webhook endpoint `https://ehsandar.dev/store/api/webhooks/stripe`.
4. `systemctl restart baldosa-api` and check its log: no "store link misconfigured" line, and "store
   listener" on `127.0.0.1:8090`.
5. Set the repository variable `STORE_ENABLED=true` and run `deploy` (push or Actions → Run workflow):
   `platform config` creates the `store` user and `/opt/store/releases`, installs `store.service` and the
   Caddyfile's `/store/` rules; the releases put `store-api` and `store-web` in place. `platform smoke` then
   checks `/store/api/healthz` and `/store/` too.
6. Problems with the store's or Baldosa's store settings are logged at start-up and listed on the admin site
   (Baldosa → Wallet, and the Store overview "Configuration problems"); only the affected actions fail until
   they are fixed ([Store §12.1](../20-store.md#121-when-something-is-misconfigured) lists what each does).
   Only an exposed listener or an invalid bus configuration stops the store from starting.

## 7. One-off: Ledger migration (Baldosa's coins into the platform wallet)

ADR-0026, [Coins](../05-coins-and-rentals.md) §6.1, [contract](../20-store-contract.md) "Ledger migration".
Do it after the store is deployed (§6) and **before any coin product is sold**, so nobody ever has two
balances. Baldosa runs with `BALDOSA_STORE__WALLET=local` (the default) until step 6.

1. **Rehearse on a copy.** Restore last night's `baldosa` and `store` dumps into a scratch Postgres, point a
   local Baldosa and store at them, and run steps 3–5 there. Fix anything before touching production.
2. **Freeze coin writes.** Announce a short window, then stop Baldosa's writes:
   `sudo systemctl stop baldosa-api` (the wall stays up: it is served from the bucket). The store keeps
   running; nobody can buy coins yet.
3. **Check Baldosa's books:** `platform run baldosa-api admin check-ledger` must say `ledger OK`.
4. **Dry run:** `platform run baldosa-api admin migrate-ledger --dry-run` prints the member transfers,
   vouchers and members it would send, and the totals. Note them.
5. **Migrate:** `platform run baldosa-api admin migrate-ledger`. It imports every member transfer (in
   order, in batches of `limits.store.import_batch_max`) and every voucher with its redemptions, then
   compares **every** member's wallet balance with Baldosa's and runs the wallet's own check. Any difference
   → it exits 1 and lists the members: do **not** switch; investigate (the store admin shows the imported
   `migration` transfers). It is safe to re-run at any time: imported items are skipped (`already`).
6. **Switch:** add `BALDOSA_STORE__WALLET=store` to `/etc/baldosa/env`, then
   `sudo systemctl start baldosa-api`. Check: Admin → Wallet says "The platform wallet in the store"; rent a
   tile with a test account and see its hold captured (Admin → Bus, `wallet-capture` *done*); the member's
   wallet screen shows the same balance as before and links to `/store/wallet`.
7. **Identity:** ask for the permission changes in identity's config (below) in the same deploy or the next.

**Rollback** (before any rental was paid from the wallet): set `BALDOSA_STORE__WALLET=local` and restart;
Baldosa's ledger was not changed by the migration. After rentals were paid from the wallet, a rollback
needs those wallet movements copied back by hand: avoid it, fix forward.

**Hold TTL:** Baldosa's `limits.store.hold_ttl_secs` must equal the store's `limits.wallet.hold_ttl_secs`
(600 s by default on both sides); change both together.

**Permissions after the switch** (identity's `[roles.member]`): `baldosa.voucher.redeem` no longer does
anything in `store` mode (members redeem with `store.wallet.voucher.redeem`, already granted); remove it once
production runs on the wallet. Admin voucher actions sit under `baldosa.admin.*` and answer `vouchers_moved`;
no change is needed. `baldosa.admin.wallet.resolve` (new) is covered by `baldosa.admin.*`.

**Later: retire Baldosa's ledger tables.** After a few weeks on the wallet with clean checks on both sides,
a new migration drops `postings`, `transfers`, `accounts`, `voucher_redemptions`, `vouchers` and
`rentals.transfer_id`, and the code paths of `local` mode go with it (`store.wallet` disappears). Take a
dump of those tables first and keep it with the backups.
