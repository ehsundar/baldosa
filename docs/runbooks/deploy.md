# Runbook · Deploy

Files: [`.github/workflows/deploy.yml`](../../.github/workflows/deploy.yml),
[`platform/deploy.sh`](../../platform/deploy.sh) (runs on the VM; there it is the command `platform`),
[`platform/caddy/Caddyfile`](../../platform/caddy/Caddyfile), [`platform/systemd/`](../../platform/systemd/). Layout and reasons: [Infrastructure](../09-infrastructure.md),
[ADR-0019](../adr/0019-native-processes-one-caddy-monorepo.md). One-time prerequisites: [server setup](server-setup.md).

## Normal deploy (push a `v*` tag)

Only a `v*` tag deploys to production; pushes to `main` run no CI at all
([Infrastructure §6](../09-infrastructure.md#6-cicd)). From a clean `main`: `just release v1.2.3` (runs
`just ci` locally, pushes `main`, then tags it and pushes the tag; `SKIP_LOCAL_CI=1` skips the local run). To re-run the deploy of an existing tag: `just deploy v1.2.3`, or
*Run workflow* in the Actions tab with the tag as ref (any other ref is refused). Then:

1. **Checks and builds, in parallel.** The server, identity and web checks run; `baldosa` and `identity`
   compile natively (release, warm `rust-cache`) into `baldosa-api.tar.gz` and `identity.tar.gz`; the web
   app builds (Vite base `/baldosa/`, API at `/baldosa/api`) into `baldosa-web.tar.gz`. Nothing touches the
   VM until all of them are green.
2. **One bundle to the VM.** `platform/`, `landing/` and the tarballs are copied to
   `/opt/platform/src` (replaced whole), and the job runs there:
   ```bash
   platform config /opt/platform/src           # gateway, tunnel, units, backup scripts
   platform release identity    <sha> identity.tar.gz
   platform release baldosa-api <sha> baldosa-api.tar.gz
   platform release baldosa-web <sha> baldosa-web.tar.gz
   platform release landing     <sha> landing.tar.gz
   # then finexito-api/-web, cms-api/-web, store-api/-web, admin-web (last, so they never hold up the others)
   platform smoke                              # /auth/readyz, /baldosa/api/readyz, /baldosa/, / via the gateway
   ```
   `config` reloads Caddy only when the Caddyfile changed (after `caddy validate`), restarts cloudflared and
   and the services only when their unit or ingress changed.
   Each `release` unpacks into `releases/<sha>`, points `current` at it, restarts the service and waits for
   its health check (up to 60 s); on failure it points `current` back, restarts the old release and fails the
   job.
3. **Public check** of the same paths on `https://ehsandar.dev`.

Migrations run when the new `baldosa-api` / `identity` starts. To rebuild the whole bucket projection (e.g.
after a fresh database), on the VM: `platform run baldosa-api admin publish --all`.

## First deploy of ADR-0029 (content from the CMS)

Nothing to do by hand: the normal deploy sets it up, and every step is safe to run again.

1. `platform config` runs `cms_link_setup` ([`deploy.sh`](../../platform/deploy.sh)): it fills in what is missing
   in `/etc/cms/env`, `/etc/baldosa/env` and `/etc/finexito/env` and never changes a value that is set:
   - `CMS_STORAGE__{ENDPOINT,ACCESS_KEY_ID,SECRET_ACCESS_KEY,PUBLIC_BUCKET,PRIVATE_BUCKET}` copied from
     `BALDOSA_STORAGE__*` (the CMS stores pictures in Baldosa's buckets, under `cms/`);
   - one random shared secret per app: `CMS_APPS__BALDOSA__SECRET` = `BALDOSA_CMS__SECRET` and
     `CMS_APPS__FINEXITO__SECRET` = `FINEXITO_CMS__SECRET`.
2. The migrations drop the old listings, pictures, uploads and Finexito descriptions (a fresh start, agreed
   for this release).
3. `baldosa-api` runs its one-off start-up task `2026-12-ads-from-the-cms` before the bus starts
   ([`warmup.rs`](../../baldosa/server/crates/baldosa-api/src/warmup.rs), recorded in table `warmups`): it queues
   a rebuild of every chunk and `world.json`, then deletes the dropped listings' documents (`l/`), tile
   pictures (`i/`) and old uploads (`incoming/`, `originals/`) from the buckets. If it fails it is logged and
   tried again at the next start; the service runs either way.

To check afterwards, on the VM:

```bash
journalctl -u baldosa-api -b | grep -E 'warm-up|internal listener'   # "warm-up done", "cms:true"
journalctl -u cms -b | grep -iE 'disconnected|listening'              # no "disconnected" app
journalctl -u finexito -b | grep -i 'internal listener'
```

A missing secret never stops a service: that link is off and says so at start-up, and the work waits on the
bus until it is set (then restart the services). **Removing it later:** once every environment has run it,
delete `cms_link_setup` and its helpers from `deploy.sh` (and its call in `config()`), and the task's entry in
`warmup.rs` (`TASKS`; the whole module once it is empty). The `warmups` table can stay.

## Configuration only (without Actions)

```bash
just deploy-config        # ssh alias `hetzner`; needs platform/ and landing/ committed
```

It copies `platform/` and `landing/` to `/opt/platform/src` and runs `platform config` and
`platform smoke`. Binaries and web builds are only built by the workflow (they must be built on Linux).

## Rollback

```bash
just rollback baldosa-api          # or identity | baldosa-web | store-api | store-web | landing | …; on the VM: platform rollback <app>
just vm-status                     # current release of each app
```

`rollback` points `current` at the previous release (kept in `<root>/.previous`) and restarts; running it
again goes forward again. Older releases are in `/opt/<app>/releases/` and `/srv/www/<app>/releases/` (the
newest five); to go further back, on the VM: `ln -sfn releases/<sha> /opt/baldosa/current && systemctl
restart baldosa-api`.

**If the bad release ran a migration**, the old code must be compatible with the new schema. Our rule —
*migrations are additive and backwards-compatible for one release* — makes this safe. If not, restore from
backup ([backup & restore](backup-restore.md)).

## Local checks before a release

```bash
just check             # what CI checks
just caddy-check       # both Caddyfiles validate
just backup-rehearse   # backup → MinIO → restore → identical row counts
```

## Migration rules (expand / contract)

- Release N: add new columns/tables (nullable or with defaults); code writes both old and new.
- Release N+1: code reads new only.
- Release N+2: drop old columns.
