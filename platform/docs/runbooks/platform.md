# Runbook · Platform

The platform is what every app on `ehsandar.dev` shares: the tunnel, the Caddy gateway, the identity
service, PostgreSQL on the host and the backups ([ADR-0016](../../../docs/adr/0016-platform-identity-service-and-gateway.md),
[ADR-0017](../../../docs/adr/0017-single-origin-path-routing.md), [ADR-0018](../../../docs/adr/0018-shared-host-postgresql.md),
[ADR-0019](../../../docs/adr/0019-native-processes-one-caddy-monorepo.md), [ADR-0040](../../../docs/adr/0040-one-process-in-production.md), [Infrastructure](../infrastructure.md),
[Identity & gateway](../../../identity/docs/identity.md)).

| Where (on the VM) | What |
|---|---|
| `/opt/platform/src` | The deployed `platform/` and `landing/`; `platform` = `platform/deploy.sh` |
| `/etc/caddy/`, `/etc/cloudflared/config.yml`, `/etc/systemd/system/baldosa.service`, `/etc/baldosa/production.toml` (`[serve] apps`: what runs), the peer map in `/etc/postgresql/17/main/pg_ident.conf` | Installed by `platform config` |
| `/etc/baldosa/secrets.toml` (640, `root:baldosa`), `/etc/cloudflared/env`, `/etc/platform/backup.env` | Secrets ([`secrets.example.toml`](../../config/secrets.example.toml)) |
| `/opt/baldosa` (the binary of every app), `/srv/www/{tiles,todos,cms,store,admin,landing}` | Releases and `current` |
| host PostgreSQL 17 | One database, `baldosa` (and `baldosa_staging`): a schema per app and the shared `bus` ([ADR-0034](../../../docs/adr/0034-one-database-schema-per-app.md); until the cut-over of §9, one database per app); container/VPN passwords in `/root/platform-db-credentials` |

## 1. A new VM

[Server setup](server-setup.md) walks through it: create the VM, `platform/setup.sh`, fill in the secret
files, point DNS at the tunnel, run the deploy workflow.

## 2. Day to day

| Task | Command (on the VM) |
|---|---|
| What runs | `platform status` (or `just vm-status` from a laptop) |
| Check every route | `platform smoke` |
| Logs | `journalctl -u baldosa -f` (every app; one app: `journalctl -u baldosa -o cat \| grep '"app":"tiles"'`); `journalctl -u caddy -u cloudflared` |
| Restart the apps | `systemctl restart baldosa` (every app at once: they are one process; or `caddy`, `cloudflared`) |
| Take an app out (crash loop) | Drop it from `[serve] apps` in `platform/config/production.toml`, `just deploy-config`; on the VM in a hurry: edit `/etc/baldosa/production.toml` and `systemctl restart baldosa` (the next `platform config` puts Git's file back) |
| Check the configuration | `BALDOSA_CONFIG=/etc/baldosa/production.toml:/etc/baldosa/secrets.toml /opt/baldosa/current/baldosa check` (the served apps; or name one) |
| Suspend / restore a person everywhere | Admin site → Platform → People ([Admin site](../../../admin/docs/admin.md)), or `platform run identity admin suspend someone@example.com` (`restore`) |
| Give someone a role | Admin site → Platform → People → **Grant a role** (within your own access), or `platform run identity admin grant someone@example.com cms.editor` |
| Baldosa admin | `platform run tiles admin …` ([admin operations](../../../tiles/docs/runbooks/admin-operations.md)) |
| Who signed in | `sudo -u postgres psql baldosa -c "SELECT at, app_id, provider, outcome, ip FROM identity.sign_in_events ORDER BY at DESC LIMIT 50"` |
| A database shell | `sudo -u baldosa psql -U tiles baldosa` (as the app's role, through the peer map: its schema first on the search path; or, from the VPN, `psql -h 10.77.77.1 -U tiles baldosa`) |
| The bus of every app | Admin site → Bus (filter by app), or `sudo -u baldosa psql -U bus baldosa` (`SELECT * FROM bus.timeline WHERE correlation_id = '…'`); `platform run bus upkeep` releases expired leases and prunes now |
| Backups | `systemctl list-timers platform-backup.timer`; `journalctl -u platform-backup` ([backup & restore](backup-restore.md)) |

## 3. Adding an app

See [Identity §11](../../../identity/docs/identity.md#11-adding-an-app) and the checklist in
[Apps §7](../../../kit/docs/app-template.md#7-a-new-app). On the VM: give it its role and schema (its name in
`apps` of `platform/postgres/setup-host.sh` and `peer-map.sh`, then `sudo platform/postgres/setup-host.sh`
once, which also writes the peer map), its keys in `/etc/baldosa/secrets.toml`, and release: the app runs
in `baldosa.service` once it is in `[serve] apps` of `platform/config/production.toml`, and `deploy.sh`
checks its health at `/<id>/api/healthz` through the gateway (another path: `app_health` in `deploy.sh`).
No OS user, secrets file or unit of its own (ADR-0040). Dropping an app: take it out of `[serve] apps` and
the Caddyfile; its schema and role stay until a person drops them.
Its admin section appears on the admin site by itself once it serves `GET /v1/admin`
([Admin site §4](../../../admin/docs/admin.md#4-adding-admin-to-an-app-the-kit)); removing the app's `[apps.<id>]` block
removes it there.

## 4. Rotating secrets

| Secret | How |
|---|---|
| Signing key | [Identity §7](../../../identity/docs/identity.md#7-signing-keys) |
| Service secret of an app | New `openssl rand -hex 32` in `/etc/baldosa/secrets.toml` under both keys (`identity.apps.tiles.service_secret`, `tiles.auth.service_secret`); `systemctl restart baldosa` |
| Google client secret | Google Cloud console → new secret → `/etc/baldosa/secrets.toml` (`identity.google.client_secret`) → `systemctl restart baldosa` |
| Tunnel token | Zero Trust → Networks → Tunnels → `hetzner` → refresh → `/etc/cloudflared/env` → `systemctl restart cloudflared` |
| Store ↔ Baldosa secret | New `openssl rand -hex 32` in `/etc/baldosa/secrets.toml` under both keys (`store.subscribers.tiles.secret`, `tiles.store.secret`); `systemctl restart baldosa` |
| Stripe keys | Stripe dashboard → new restricted key / roll the webhook signing secret → `/etc/baldosa/secrets.toml` (`store.stripe.secret_key`, `store.stripe.webhook_secret`) → `systemctl restart baldosa` |
| R2 keys | `/etc/baldosa/secrets.toml` (`tiles.storage.*`, `cms.storage.*`) or `/etc/platform/backup.env`; `systemctl restart baldosa` (the backup reads its file at each run) |
| Database password (containers, VPN) | `sudo platform/postgres/setup-host.sh --rotate <role>`, then the app's `.env`. Native services have none (peer) |

The secrets file holds flat dotted keys (`store.stripe.secret_key = "…"`); keep its mode `640` and group
`baldosa` (`platform config` resets both).

## 5. One-off: CRM → CMS switch-over

The content service was renamed from `crm` to `cms` ([decision log](../../../docs/decision-log.md), 2026-12-09). Done on
2026-12-09; kept for the record (names as they were then: since ADR-0033 the units are `baldosa@<app>`
and the secrets TOML). There are no real users and the content is only the
showcase seed, so nothing is migrated: the new service starts empty and is seeded again.

1. **Before pushing**, on the VM, give the CMS its database (idempotent; the old checkout's script takes any
   name): `sudo /opt/platform/src/platform/postgres/setup-host.sh --databases cms`, then stop the old
   service, which holds port 8084 that `baldosa@cms.service` needs: `systemctl disable --now crm.service`.
2. Edit `/etc/platform/backup.env`: `BACKUP_DATABASES="identity baldosa todos cms"`.
3. Push `main` and let `deploy` run. Its `platform config` step creates the `cms` user,
   `/opt/cms/releases`, installs `baldosa@cms.service` and the new Caddyfile (`/cms/`, `cms_pages`); the releases put
   `cms-api` and `cms-web` in place, and identity's migration `0004_cms_roles.sql` renames granted `crm.*`
   roles to `cms.*`. `platform smoke` must pass `/cms/api/healthz` and `/cms/`.
4. Seed the content: `platform run cms seed` (the VM's `just cms-seed`), then check a page, e.g.
   `/tiles/pages/…`.
5. Retire the old service and its leftovers (`platform config` never removes units):
   ```sh
   rm /etc/systemd/system/crm.service; systemctl daemon-reload   # stopped in step 1
   for n in crm crm_staging; do sudo -u postgres dropdb --if-exists $n; sudo -u postgres dropuser --if-exists $n; done
   rm -rf /opt/crm /srv/www/crm /etc/crm
   userdel crm
   ```
6. Check `platform status` lists `cms-api` and no `crm`, and that the next `platform-backup` run dumps `cms`.

## 6. One-off: the store's first deploy

Done on 2026-12-12; kept for the record, with the names of the time (since ADR-0040 the units, users
and per-app secrets files below are one `baldosa.service`, user `baldosa` and `/etc/baldosa/secrets.toml`). The store ([Store](../../../store/docs/store.md)) is a new app. Pushing `main` before any of this is safe:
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

Messaging ([Messaging](../../../messaging/docs/messaging.md)) is built into the one binary but not started:
it is not in `[serve] apps` of `platform/config/production.toml` (ADR-0040).
Until then the apps' inbox mounts answer 502, which the bells treat as "not yet" and stay hidden.

**What is lost until then.** The bus fans a message out when it is published, to the subscriptions that
exist at that moment ([Bus](../../../bus/docs/bus.md)), and messaging's subscriptions are first written when
it first starts. So Baldosa's rental reminders (`tiles.messaging.request`; the rentals are still marked as
reminded), the store's receipts, identity's invitations (`identity.user.created`) and CMS copy edits
published before that first start never reach messaging. Copy is recovered in step 5; the rest is not
sent afterwards.

To switch it on:

1. **Resend.** Create the account (EU region), add the domain `ehsandar.dev` and put the records it gives
   in Cloudflare (DNS only, not proxied): the DKIM `TXT` (`resend._domainkey`), and the `MX` and SPF `TXT`
   of its return-path subdomain (`send.ehsandar.dev`). Add DMARC if there is none:
   `_dmarc.ehsandar.dev TXT "v=DMARC1; p=none; rua=mailto:<owner's address>"`; move to `p=quarantine` after a
   few weeks of clean reports. Wait until Resend shows the domain verified.
2. In Resend, create an API key (sending access, this domain only) and a webhook to
   `https://ehsandar.dev/messaging/hooks/resend` for `email.delivered`, `email.bounced`, `email.complained`,
   `email.failed` and `email.suppressed`; copy its signing secret (`whsec_…`).
3. On the VM, put the key and the webhook secret in `/etc/baldosa/secrets.toml`
   (`messaging.connectors.resend.api_key`, `messaging.connectors.resend.webhook_secret`;
   [`secrets.example.toml`](../../config/secrets.example.toml)). The
   senders are per app (`[channels.email.senders]`: `hello@`, `baldosa@`, `todos@`, `store@` on
   `ehsandar.dev`); Resend sends from any address of a verified domain, so nothing else is needed. Messaging's
   schema and role in `baldosa` already exist (ADR-0034's cut-over; `setup-host.sh` lists `messaging` and is
   safe to run again), and the nightly dump of `baldosa` covers it.
4. On the VM, `platform messaging-link` fills in the one secret messaging shares with identity
   (`messaging.identity.service_secret` = `identity.apps.messaging.service_secret`, for reading people) and
   messaging's `messaging.unsubscribe.secret`, never changing a value that is set. Then add `"messaging"`
   to `[serve] apps` in `platform/config/production.toml`, commit, and from the laptop on a clean `main`
   `just release`: `baldosa.service` restarts with messaging in it, and `platform smoke` checks
   `/messaging/api/healthz`.
5. Copy reaches messaging only from the CMS's `cms.document.*` events: run
   `platform run cms resend --app messaging` once. Then check the admin site: Messaging → Overview (no
   configuration problems, every template has copy), and Campaigns → compose `platform.notice` to yourself →
   **Send me a test** for one real email end to end (delivered in Messages, and the webhook's status).
   Transactional templates have no test button; they are checked by the next real reminder, receipt or
   invitation.
6. From then on, Baldosa's reminders follow its next `rentals-remind` pass (only for rentals not already
   marked as reminded), receipts the next paid order, invitations the next Invite.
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

**Permissions:** identity's `[roles.member]` no longer has `tiles.voucher.redeem` (members redeem with
`store.wallet.voucher.redeem`); `tiles.admin.wallet.resolve` is covered by `tiles.admin.*`.

## 9. One-off: one database (the ADR-0034 cut-over)

[ADR-0034](../../../docs/adr/0034-one-database-schema-per-app.md). Production still runs the release before
ADR-0034: one database per app (`identity`, `tiles`, `todos`, `cms`, `store`, and `messaging` if it was
ever switched on), each with the app's tables in `public` and its own copy of the bus in `bus`. `main` since
ADR-0034 reads and writes only `baldosa` (a schema per app, one bus) and runs a new app, `bus`. So the first
release of `main` needs this cut-over first: **do not tag `main` before it**. It is the owner's to run,
on the VM as root; nothing here is automated.

**What moves:** each old database's `public` schema becomes schema `<app>` of `baldosa`, with its tables,
data, sequences and its record of migrations (`_sqlx_migrations`, which is where `main` looks for it).
**What does not:** the old buses (messages, deliveries, schedules' history; the owner, 2026-12-18). Each app
declares its subscriptions and schedules again when it starts, on the one bus. Nothing in flight is lost
as long as the old buses have nothing waiting: step 3 checks.

**Downtime:** from step 2 to the end of step 9: the copy (seconds for databases this size) and the deploy
workflow's run, build included, unless the build is done before (step 9). Sign-in and every app's API
answer 502; the wall stays visible (it is served from the bucket).

**Done on 2026-12-19** (release `453c62f`): §9.2 ran with the fixes now in it (step 6's dumps need a
folder `postgres` can write), the apps were down for about five minutes, and the old databases are dropped
(§9.3.4, after a restore of a fresh dump of `baldosa` into a scratch database matched). Left: 9.3.3 and the
R2 restore rehearsal of 9.3.4, then `rm -r /var/backups/adr-0034`. Kept below as the record.

### 9.1 Rehearse first

On the laptop, with last night's dumps (read credentials for `baldosa-backups` in the shell, never in a
file; [backup & restore](backup-restore.md)):

1. Start a throwaway `postgres:17` container and create the production roles in it, as plain logins:
   `identity`, `tiles`, `todos`, `cms`, `store`, `messaging`, `bus`, and `backup`.
2. Restore each app's dump into a database of its name, owned by the app's role (`pg_restore --no-owner
   --role=<app> -d <app>`).
3. Build `baldosa` in it with the same script as production: in the container, source
   `platform/postgres/platform-db.sh` and run `ensure_platform_db baldosa "" identity tiles todos cms store
   messaging` (with `psql_root` and `log` defined as in `setup-host.sh`).
4. Run steps 4–6 below against the container (`psql -h localhost -U postgres` instead of `sudo -u postgres
   psql`).
5. Start the release you will tag against the copy: `baldosa --config <a file pointing every
   [<app>.database] url at the container> serve` (no `[serve] apps`: every app, the bus app included).
   Every app must start (migrations newer than production's apply on top), `/healthz` of each must answer,
   and the admin site's Bus section must list every app's subscriptions. Sign in with the dev form, look at
   a few people, orders and tiles.

Fix anything here before touching production. Note how long step 5 took.

### 9.2 The cut-over (on the VM, as root)

1. **The new platform files.** On the VM, bring the checkout to the commit you will tag:
   `cd /root/code/baldosa && git pull --ff-only`. Everything below runs from there; the deployed copy in
   `/opt/platform/src` is replaced by the release in step 8.

2. **Stop every app** (start of the downtime). Close any other session on the old databases first (the
   owner's own): step 6 copies them with `CREATE DATABASE … TEMPLATE`, which needs them idle.
   ```bash
   systemctl stop 'baldosa@*'
   systemctl stop platform-backup.timer     # no backup of half-moved databases tonight
   ```

3. **Nothing waiting on the old buses.** For each old database (`identity tiles todos cms store`, and
   `messaging` if it exists):
   ```bash
   for db in identity tiles todos cms store messaging; do
     sudo -u postgres psql -X -At -d "$db" -c "SELECT '$db', status, count(*) FROM bus.deliveries
       WHERE status IN ('pending','running','failed','dead') GROUP BY status" 2>/dev/null
   done
   ```
   Pending or failed deliveries would not run again on the new bus. Few and harmless (a sweep, a
   reconcile that reruns on its schedule anyway): note them and go on. Anything that moves money or grants
   (`store` `fulfil`, `wallet`, `lines`, `payments`; `tiles` `grants`, `wallet-*`): start the old release
   again (`systemctl start baldosa@<app>`), let it finish or retry it from that app's Bus screen, and
   start again from step 2.

4. **Last dumps of the old databases**, kept on the VM until step 9.3 (the old databases stay too):
   ```bash
   install -d -m 700 -o backup /var/backups/adr-0034
   install -d -m 700 -o postgres /var/backups/adr-0034-schemas   # step 6 writes here as postgres
   for db in identity tiles todos cms store messaging; do
     sudo -u postgres psql -X -At -c "SELECT 1 FROM pg_database WHERE datname = '$db'" | grep -q 1 || continue
     sudo -u backup pg_dump -Fc -d "$db" -f "/var/backups/adr-0034/$db.dump"
   done
   ls -l /var/backups/adr-0034
   ```

5. **Database `baldosa`, its schemas and roles** (idempotent; also creates role `bus` and grants every app
   role CONNECT on `baldosa`). It restarts PostgreSQL, which is fine with the apps stopped:
   ```bash
   platform/postgres/setup-host.sh
   ```
   Every app schema in `baldosa` must be empty before the copy (the apps have never run on it). The copy
   drops each one with `RESTRICT`, so a schema that is not empty stops it.

6. **Copy each app's tables.** For each old database: a scratch copy (`TEMPLATE`, so the old database itself
   is never changed), in which `public` becomes `<app>` and `btree_gist` stays in a new `public` (where it
   lives in `baldosa`); then a dump of schema `<app>` alone, restored into `baldosa` with its owners. The
   old bus is left behind with the scratch copy.
   ```bash
   for app in identity tiles todos cms store messaging; do
     sudo -u postgres psql -X -At -c "SELECT 1 FROM pg_database WHERE datname = '$app'" | grep -q 1 || continue
     tmp="adr0034_$app"
     sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 \
       -c "DROP DATABASE IF EXISTS $tmp" -c "CREATE DATABASE $tmp TEMPLATE $app"
     sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 -d "$tmp" \
       -c "ALTER SCHEMA public RENAME TO $app" \
       -c "CREATE SCHEMA public" \
       -c "DO \$\$ BEGIN IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'btree_gist')
             THEN ALTER EXTENSION btree_gist SET SCHEMA public; END IF; END \$\$"
     sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 -d baldosa -c "DROP SCHEMA $app RESTRICT"
     sudo -u postgres pg_dump -Fc -n "$app" -d "$tmp" -f "/var/backups/adr-0034-schemas/$app.schema.dump"
     sudo -u postgres pg_restore --exit-on-error -d baldosa "/var/backups/adr-0034-schemas/$app.schema.dump"
     sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 -d baldosa \
       -c "ALTER SCHEMA $app OWNER TO $app" -c "ALTER ROLE $app SET search_path = $app, public"
     sudo -u postgres dropdb "$tmp"
     echo "$app copied"
   done
   platform/postgres/setup-host.sh      # once more: re-asserts ownership, grants and search paths
   ```
   An app that never had a database (messaging, if it was never switched on) keeps the empty schema
   `setup-host.sh` made; its migrations fill it at start-up. Moving `btree_gist` needs a superuser (its
   objects are not the app's), which is why this runs as `postgres`. Tried on throwaway databases on
   2026-12-18 (a table with a `btree_gist` exclusion constraint, `_sqlx_migrations`, a `bus` schema): data
   and migrations arrived in the new schema, the constraint still held, the old bus stayed behind, the
   source database was unchanged and step 7's counts matched.

7. **Check the copy:** the same exact row counts on both sides, table by table. For each copied app:
   ```bash
   count() { # database schema → "table rows" lines, sorted
     sudo -u postgres psql -X -At -d "$1" -c "SELECT format('SELECT %L, count(*) FROM %I.%I;', tablename,
       schemaname, tablename) FROM pg_tables WHERE schemaname = '$2' ORDER BY 1" \
       | sudo -u postgres psql -X -At -d "$1" -F ' ' | sort
   }
   for app in identity tiles todos cms store; do
     diff <(count "$app" public) <(count baldosa "$app") >/dev/null && echo "$app: same" || echo "$app: DIFFERENT"
   done
   ```
   Every app must say `same` (add `messaging` if it was copied). `DIFFERENT`: stop, keep the apps stopped,
   and look (`diff` without `>/dev/null` shows which table); the old databases are untouched, so going back
   is starting the old release again (9.4).

8. **Backups of the one database.** In `/etc/platform/backup.env` set `BACKUP_DATABASES="baldosa"`, then
   `systemctl start platform-backup.timer`. Dumps go to `baldosa-backups` `pg/baldosa/YYYY/MM/DD.dump`; the
   old databases' prefixes keep their retention and expire on their own.

9. **Release `main`:** `just release`, from the laptop (`SKIP_LOCAL_CI=1` if `just ci` passed on this commit
   before step 2, and better: `RELEASE_ONLY=build` before step 2, then `RELEASE_ONLY=deploy` here, to shorten the downtime). Never
   before step 8: a release that
   reaches the VM first starts every app on the empty `baldosa` (step 6 then refuses to copy over the
   schemas they made, but the apps would have answered from an empty database meanwhile). The release installs the new
   `platform/` (Caddy's `/bus/api`, `baldosa@bus`, `production.toml` pointing every app at `baldosa`), drops
   the secrets of the links ADR-0034 removed, creates the OS user `bus`, and starts every app on `baldosa`,
   the bus app included (end of the downtime). If the release fails its health check it rolls back to the
   old binary under the new configuration, which cannot work: then follow 9.4.

### 9.3 After the release

1. `platform status` (every `baldosa@*` active, `baldosa@bus` among them) and `platform smoke`.
2. The admin site: the **Bus** section lists every app's subscriptions and schedules; filter by app; no
   dead letters. Sign in, open the wall, rent a tile with a test account (Bus → Messages, app `tiles`: the
   rental's `tiles.wallet.capture` *done*), look at an order and a person.
3. The next morning: `journalctl -u platform-backup` shows a dump of `baldosa`; `r2 list` shows
   `pg/baldosa/…` (backup & restore runbook).
4. **Rehearse a restore of that dump** ([backup & restore](backup-restore.md), "Restore rehearsal": `just
   backup-rehearse pg/baldosa/YYYY/MM/DD.dump` with read credentials) and add a line to its rehearsal log.
   Only then drop the old databases (and their staging copies, if any), and the cut-over dumps:
   ```bash
   for db in identity tiles todos cms store messaging; do
     sudo -u postgres dropdb --if-exists "$db"; sudo -u postgres dropdb --if-exists "${db}_staging"
   done
   rm -r /var/backups/adr-0034 /var/backups/adr-0034-schemas
   ```
   Then remove `local sameuser all peer` from `platform/postgres/setup-host.sh` (it kept the old databases
   reachable) in a commit, and re-run the script.

### 9.4 Going back

Before the old databases are dropped, going back is always possible, losing what was written on `baldosa`
since step 9:

1. `systemctl stop 'baldosa@*'`.
2. Deploy the previous tag again (the deploy workflow, run by hand on that tag): it reinstalls the old
   `platform/` (configuration pointing each app at its own database, no bus app) and the old binary.
   `platform rollback baldosa` alone is not enough: it switches the binary, not the configuration. The
   secrets the new release dropped (`obsolete_secrets` in `deploy.sh`) are not restored: the old links they
   signed stay off until they are put back from the password manager, and `platform messaging-link` fills in
   messaging's.
3. `systemctl disable --now baldosa@bus`; `BACKUP_DATABASES` back to the old list.
4. To try again later: `DROP SCHEMA <app> CASCADE` for each app schema in `baldosa` (and `bus`'s tables
   with `DROP SCHEMA bus CASCADE`), re-run `setup-host.sh`, and start again from 9.2.
