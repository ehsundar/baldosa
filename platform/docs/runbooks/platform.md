# Runbook · Platform

The platform is what every app on `ehsandar.dev` shares: the tunnel, the Caddy gateway, the identity
service, PostgreSQL on the host and the backups ([ADR-0016](../../../docs/adr/0016-platform-identity-service-and-gateway.md),
[ADR-0017](../../../docs/adr/0017-single-origin-path-routing.md), [ADR-0018](../../../docs/adr/0018-shared-host-postgresql.md),
[ADR-0019](../../../docs/adr/0019-native-processes-one-caddy-monorepo.md), [Infrastructure](../infrastructure.md),
[Identity & gateway](../../../identity/docs/identity.md)).

| Where (on the VM) | What |
|---|---|
| `/opt/platform/src` | The deployed `platform/` and `landing/`; `platform` = `platform/deploy.sh` |
| `/etc/caddy/`, `/etc/cloudflared/config.yml`, `/etc/systemd/system/baldosa@.service` (+ `baldosa@<app>.service.d/`), `/etc/baldosa/production.toml` | Installed by `platform config` |
| `/etc/baldosa/secrets/<app>.toml` (640, `root:<app>`), `/etc/cloudflared/env`, `/etc/platform/backup.env` | Secrets ([`secrets.example.toml`](../../config/secrets.example.toml)) |
| `/opt/baldosa` (the binary of every app), `/srv/www/{tiles,finexito,cms,store,admin,landing}` | Releases and `current` |
| host PostgreSQL 17 | `identity`, `tiles`, `finexito`, `cms`, `store`, `messaging` and their `_staging` copies; container/VPN passwords in `/root/platform-db-credentials` |

## 1. A new VM

[Server setup](server-setup.md) walks through it: create the VM, `platform/setup.sh`, fill in the secret
files, point DNS at the tunnel, run the deploy workflow.

## 2. Day to day

| Task | Command (on the VM) |
|---|---|
| What runs | `platform status` (or `just vm-status` from a laptop) |
| Check every route | `platform smoke` |
| Logs | `journalctl -u baldosa@tiles -u baldosa@identity -f` (every app: `-u 'baldosa@*'`); `journalctl -u caddy -u cloudflared` |
| Restart an app | `systemctl restart baldosa@tiles` (or `baldosa@identity`, …, `caddy`, `cloudflared`) |
| Check the configuration | `BALDOSA_CONFIG=/etc/baldosa/production.toml:/etc/baldosa/secrets/tiles.toml /opt/baldosa/current/baldosa check tiles` |
| Suspend / restore a person everywhere | Admin site → Platform → People ([Admin site](../../../admin/docs/admin.md)), or `platform run identity admin suspend someone@example.com` (`restore`) |
| Give someone a role | Admin site → Platform → People → **Grant a role** (within your own access), or `platform run identity admin grant someone@example.com cms.editor` |
| Baldosa admin | `platform run tiles admin …` ([admin operations](../../../tiles/docs/runbooks/admin-operations.md)) |
| Who signed in | `sudo -u postgres psql identity -c "SELECT at, app_id, provider, outcome, ip FROM sign_in_events ORDER BY at DESC LIMIT 50"` |
| A database shell | `sudo -u postgres psql tiles` (or, from the VPN, `psql -h 10.77.77.1 -U tiles tiles`) |
| Backups | `systemctl list-timers platform-backup.timer`; `journalctl -u platform-backup` ([backup & restore](backup-restore.md)) |

## 3. Adding an app

See [Identity §11](../../../identity/docs/identity.md#11-adding-an-app): register it in the identity config, give it a database
(`sudo platform/postgres/setup-host.sh --databases "<id>"`), build it into the binary as an app crate
([Apps §7](../../../kit/docs/app-template.md)), give it a section in `platform/config/production.toml`, add it to `apps` in
`platform/deploy.sh` (with its health URL) and to the app list in `deploy.yml`, add its path rules to
`platform/caddy/Caddyfile`, and deploy: `baldosa@<id>` and its OS user come with it.
Its admin section appears on the admin site by itself once it serves `GET /v1/admin`
([Admin site §4](../../../admin/docs/admin.md#4-adding-admin-to-an-app-the-kit)); removing the app's `[apps.<id>]` block
removes it there.

## 4. Rotating secrets

| Secret | How |
|---|---|
| Signing key | [Identity §7](../../../identity/docs/identity.md#7-signing-keys) |
| Service secret of an app | New `openssl rand -hex 32` in `/etc/baldosa/secrets/identity.toml` (`identity.apps.baldosa.service_secret`) and `/etc/baldosa/secrets/tiles.toml` (`tiles.auth.service_secret`); `systemctl restart baldosa@identity baldosa@tiles` |
| Google client secret | Google Cloud console → new secret → `/etc/baldosa/secrets/identity.toml` → `systemctl restart baldosa@identity` |
| Tunnel token | Zero Trust → Networks → Tunnels → `hetzner` → refresh → `/etc/cloudflared/env` → `systemctl restart cloudflared` |
| Store ↔ Baldosa secret | New `openssl rand -hex 32` in `/etc/baldosa/secrets/store.toml` (`store.subscribers.baldosa.secret`) and `/etc/baldosa/secrets/tiles.toml` (`tiles.store.secret`); `systemctl restart baldosa@store baldosa@tiles` |
| Stripe keys | Stripe dashboard → new restricted key / roll the webhook signing secret → `/etc/baldosa/secrets/store.toml` (`store.stripe.secret_key`, `store.stripe.webhook_secret`) → `systemctl restart baldosa@store` |
| R2 keys | `/etc/baldosa/secrets/tiles.toml` or `/etc/platform/backup.env`; `systemctl restart baldosa@tiles` (the backup reads its file at each run) |
| Database password (containers, VPN) | `sudo platform/postgres/setup-host.sh --rotate <role>`, then the app's `.env`. Native services have none (peer) |

Each secrets file holds flat dotted keys (`store.stripe.secret_key = "…"`); keep its mode `640` and group the
app (`platform config` resets both).

## 5. One-off: CRM → CMS switch-over

The content service was renamed from `crm` to `cms` ([decision log](../../../docs/decision-log.md), 2026-12-09). Done on
2026-12-09; kept for the record (names as they were then: since ADR-0033 the units are `baldosa@<app>`
and the secrets TOML). There are no real users and the content is only the
showcase seed, so nothing is migrated: the new service starts empty and is seeded again.

1. **Before pushing**, on the VM, give the CMS its database (idempotent; the old checkout's script takes any
   name): `sudo /opt/platform/src/platform/postgres/setup-host.sh --databases cms`, then stop the old
   service, which holds port 8084 that `baldosa@cms.service` needs: `systemctl disable --now crm.service`.
2. Edit `/etc/platform/backup.env`: `BACKUP_DATABASES="identity baldosa finexito cms"`.
3. Push `main` and let `deploy` run. Its `platform config` step creates the `cms` user,
   `/opt/cms/releases`, installs `baldosa@cms.service` and the new Caddyfile (`/cms/`, `cms_pages`); the releases put
   `cms-api` and `cms-web` in place, and identity's migration `0004_cms_roles.sql` renames granted `crm.*`
   roles to `cms.*`. `platform smoke` must pass `/cms/api/healthz` and `/cms/`.
4. Seed the content: `platform run cms seed` (the VM's `just cms-seed`), then check a page, e.g.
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

Done on 2026-12-12; kept for the record, with today's names. The store ([Store](../../../store/docs/store.md)) is a new app. Pushing `main` before any of this is safe:
`deploy` builds and checks the store but releases it only when the repository variable
`STORE_ENABLED` is `true` (Settings → Secrets and variables → Actions → Variables), and the smoke tests skip
`/store` until it has a release. Baldosa runs with the store link off while `tiles.store.secret` is empty
(and logs, never crashes, on a weak one). To switch the store on:

1. On the VM, give it its database (idempotent): `sudo /opt/platform/src/platform/postgres/setup-host.sh
   --databases store`.
2. Add `store` to `BACKUP_DATABASES` in `/etc/platform/backup.env`.
3. Fill in `/etc/baldosa/secrets/store.toml` from [`secrets.example.toml`](../../config/secrets.example.toml):
   Stripe keys (without them the store runs with payments off: production refuses the dev provider, and the
   admin Store overview says so) and the
   Baldosa secret, which also goes in `/etc/baldosa/secrets/tiles.toml` as `tiles.store.secret`. In Stripe, add the
   webhook endpoint `https://ehsandar.dev/store/api/webhooks/stripe`.
4. `systemctl restart baldosa@tiles` and check its log: no "store link misconfigured" line, and "store
   listener" on `127.0.0.1:8090`.
5. Set the repository variable `STORE_ENABLED=true` and run `deploy` (push or Actions → Run workflow):
   `platform config` creates the `store` user and its secrets file, and installs the Caddyfile's `/store/`
   rules; the release starts `baldosa@store` and puts `store-web` in place. `platform smoke` then
   checks `/store/api/healthz` and `/store/` too.
6. Problems with the store's or Baldosa's store settings are logged at start-up and listed on the admin site
   (Baldosa → Wallet, and the Store overview "Configuration problems"); only the affected actions fail until
   they are fixed ([Store §12.1](../../../store/docs/store.md#121-when-something-is-misconfigured) lists what each does).
   Only an exposed listener or an invalid bus configuration stops the store from starting.

## 7. One-off: messaging's first deploy (email through Resend)

Messaging ([Messaging](../../../messaging/docs/messaging.md)) is a new app. Pushing `main` before any of this is
safe: `deploy` builds and checks it but releases it only when the repository variable `MESSAGING_ENABLED` is
`true`. Until then the apps' inbox mounts answer 502, which the bells treat as "not yet" and stay hidden, and
identity keeps its user events for it (its `[subscribers.messaging]` secret is empty in production). To
switch it on:

1. **Resend.** Create the account (EU region), add the domain `ehsandar.dev` and put the records it gives
   in Cloudflare (DNS only, not proxied): the DKIM `TXT` (`resend._domainkey`), and the `MX` and SPF `TXT`
   of its return-path subdomain (`send.ehsandar.dev`). Add DMARC if there is none:
   `_dmarc.ehsandar.dev TXT "v=DMARC1; p=none; rua=mailto:<owner's address>"`; move to `p=quarantine` after a
   few weeks of clean reports. Wait until Resend shows the domain verified.
2. In Resend, create an API key (sending access, this domain only) and a webhook to
   `https://ehsandar.dev/messaging/hooks/resend` for `email.delivered`, `email.bounced`, `email.complained`,
   `email.failed` and `email.suppressed`; copy its signing secret (`whsec_…`).
3. On the VM, give messaging its database (idempotent): `sudo /opt/platform/src/platform/postgres/setup-host.sh
   --databases messaging`, and add `messaging` to `BACKUP_DATABASES` in `/etc/platform/backup.env`.
4. Put the key and the webhook secret in `/etc/baldosa/secrets/messaging.toml`
   ([`secrets.example.toml`](../../config/secrets.example.toml); `platform config` creates the file). The senders are per app (`[channels.email.senders]`: `hello@`, `baldosa@`, `finexito@`,
   `store@` on `ehsandar.dev`); Resend sends from any address of a verified domain, so nothing else is needed.
5. Set the repository variable `MESSAGING_ENABLED=true` and run `deploy`. `platform messaging-link` fills in
   the secrets shared with identity, the CMS, tiles (rental reminders) and the store (receipts), and the
   unsubscribe secret, before the release restarts the apps and starts `baldosa@messaging`; then
   `platform smoke` checks `/messaging/api/healthz`.
6. Copy reaches messaging only from the CMS: run `platform run cms resend --app messaging` once, then check
   the admin site (Messaging → Overview: no configuration problems, every template has copy; Templates →
   **Send me a test** for `platform.invitation`, `baldosa.rental-expiring` and `store.receipt`). Pending
   invitations planned while messaging was off go out as identity delivers its kept events. Baldosa's
   reminders start with its next `rentals-remind` pass (rentals already within a day of their end are
   reminded at once); receipts start with the next paid order. Neither is sent for what happened before.
7. Staging, if there ever is one, sets `messaging.channels.email.allow_only=["<owner's user id>"]` so only
   the owner is emailed.

## 8. One-off: Ledger migration (Baldosa's coins into the platform wallet)

ADR-0026, ADR-0028, [Coins](../../../tiles/docs/coins-and-rentals.md) §6.1, [contract](../../../store/docs/store-contract.md) "Ledger
migration". Baldosa no longer has its own ledger: migration **0025** drops it, and refuses to run (the
release fails its health check and rolls back) while Baldosa's ledger holds a transfer newer than the last
successful `migrate-ledger`. A database that ever held coins therefore moves them first, with the **last
release that still has the old ledger**: commit `408f9f6` (tag it, e.g. `v2026.12.12-ledger`, and deploy the
tag). Do it after the store is deployed (§6) and **before any coin product is sold**.

1. **Rehearse on a copy.** Restore last night's `tiles` (then `baldosa`) and `store` dumps into a scratch Postgres, point a
   local Baldosa (at `408f9f6`) and store at them, and run steps 3–6 there, then start the current Baldosa
   on the copy and check that 0025 applies. Fix anything before touching production.
2. **Deploy the old release** (the tag) if production is not already on it, then freeze coin writes:
   announce a short window and `sudo systemctl stop baldosa@tiles` (the wall stays up: it is served from the
   bucket).
3. **Dump the ledger** (kept with the backups; 0025 deletes it):
   `pg_dump -t accounts -t transfers -t postings -t vouchers -t voucher_redemptions -t rentals tiles`.
4. **Check Baldosa's books:** `platform run tiles admin check-ledger` must say `ledger OK`.
5. **Dry run:** `platform run tiles admin migrate-ledger --dry-run` prints the member transfers,
   vouchers and members it would send, and the totals. Note them.
6. **Migrate:** `platform run tiles admin migrate-ledger`. It imports every member transfer and every
   voucher with its redemptions, compares **every** member's wallet balance with Baldosa's and runs the
   wallet's own check. Any difference → it exits 1 and lists the members: stop and investigate (the store
   admin shows the imported `migration` transfers). Safe to re-run: imported items are skipped. Success
   writes the `wallet.migrate` audit entry that 0025 looks for.
7. **Deploy `main`** (it has no `store.wallet` setting: remove `tiles.store.wallet` from
   `/etc/baldosa/secrets/tiles.toml` if present). 0025 runs at start-up. Check: rent a tile with a test account and see its
   hold captured (Admin → Bus, `wallet-capture` *done*); the member's wallet screen shows the same balance as
   before and links to `/store/wallet`; vouchers redeem there.

**Rollback:** none to Baldosa's own ledger once 0025 ran (only the dump from step 3). Before step 7, the old
release still runs on its own ledger, untouched by the migration.

**Hold TTL:** Baldosa's `limits.store.hold_ttl_secs` must equal the store's `limits.wallet.hold_ttl_secs`
(600 s by default on both sides); change both together.

**Permissions:** identity's `[roles.member]` no longer has `baldosa.voucher.redeem` (members redeem with
`store.wallet.voucher.redeem`); `baldosa.admin.wallet.resolve` is covered by `baldosa.admin.*`.
