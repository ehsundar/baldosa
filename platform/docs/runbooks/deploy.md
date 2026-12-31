# Runbook · Deploy

Files: [`.github/workflows/deploy.yml`](../../../.github/workflows/deploy.yml),
[`platform/deploy.sh`](../../deploy.sh) (runs on the VM; there it is the command `platform`),
[`platform/caddy/Caddyfile`](../../caddy/Caddyfile), [`platform/systemd/`](../../systemd),
[`platform/config/production.toml`](../../config/production.toml). Layout and reasons:
[Infrastructure](../infrastructure.md), [ADR-0019](../../../docs/adr/0019-native-processes-one-caddy-monorepo.md),
[ADR-0033](../../../docs/adr/0033-one-binary.md), [ADR-0040](../../../docs/adr/0040-one-process-in-production.md).
One-time prerequisites: [server setup](server-setup.md).

## Normal deploy: a tag on GitHub

[ADR-0052](../../../docs/adr/0052-releases-on-github-from-a-tag.md). On a clean `main`, with the next version number:

```bash
git tag -a v1.2.3 -m "What is new"
```

```bash
git push origin main v1.2.3
```

[`deploy.yml`](../../../.github/workflows/deploy.yml) runs every check, builds everything, and then [`platform/ship.sh`](../../ship.sh) deploys it. The tag's
message is shown to people when the release has a new firmware. If a job fails, nothing was deployed: fix it and use a new
tag. If only GitHub was at fault, `gh run rerun --failed <run>` tries again.

**Set up once:** the SSH secrets ([server setup](server-setup.md) §4), and the key that signs the firmware:

```bash
gh secret set MOSAIC_FIRMWARE_KEY --env production < ~/.config/mosaic/signing-key.pem
```

## From the laptop (`just release`)

For when GitHub does not work.
It builds and deploys the checked-out `main` ([`platform/release.sh`](../../release.sh)). From a clean `main`: `just release` (or
`just release <ssh host>`, which must log in to the VM as root). Needs the dev databases and MinIO for
`just ci`, `cargo-zigbuild` with `zig`, the Rust target `x86_64-unknown-linux-gnu`, and pnpm.
`SKIP_LOCAL_CI=1` skips `just ci` (right after a green run on the same commit); `RELEASE_ONLY=build` builds
the bundle into `target/release-bundle` and stops, and `RELEASE_ONLY=deploy` then deploys that bundle (same
commit) without checking or building again. Which apps run is not a switch of the release: it is
`[serve] apps` in `platform/config/production.toml`. The release id is the commit's sha.
If mosaic's firmware has changed, the release also builds a new version of it, which needs ESP-IDF and the signing key;
`FIRMWARE_NOTES="…"` says what is new and `SKIP_FIRMWARE=1` leaves it out ([Firmware](../../../mosaic/docs/firmware.md#2-release-a-version)), together with new versions of its apps in C
([Apps §8](../../../mosaic/docs/apps.md#8-versions-and-publishing)). Then:

1. **Checks and builds, in order.** The firmware, if it is new; `just ci` (fmt, clippy, the sqlx caches, every crate's tests, the web
   checks and builds); the one binary `baldosa` is cross-compiled for the VM
   (`cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.39`, so any glibc from 2.39 runs it) into
   `baldosa.tar.gz`; the web apps build into `tiles-web.tar.gz`, `todos-web.tar.gz`, … Nothing touches
   the VM until all of them are done.
2. **One bundle to the VM.** `platform/`, `landing/` and the tarballs are copied to
   `/opt/platform/src` (replaced whole), and the script runs there:
   ```bash
   platform config /opt/platform/src --releases-follow   # gateway, tunnel, units, production.toml, peer map, backup
   platform release baldosa <sha> baldosa.tar.gz
   platform release tiles-web <sha> tiles-web.tar.gz
   platform release landing   <sha> landing.tar.gz
   # then todos-web, cms-web, store-web, `platform run store catalogue apply`, admin-web
   platform smoke                              # every served app's health and the sites, via the gateway
   platform run mosaic firmware publish …      # only with a new firmware: devices may now have it
   platform run mosaic upload mosaic-apps      # new versions wait for an admin, who publishes them on the admin site
   ```
   `config` reloads Caddy only when the Caddyfile changed (after `caddy validate`), PostgreSQL only when the
   peer map changed, and restarts cloudflared only when its unit or ingress changed. `release baldosa`
   unpacks into `/opt/baldosa/releases/<sha>`, runs `baldosa check` with the production configuration (the
   apps in `[serve] apps`; a broken configuration fails here, before anything restarts), points `current`
   at it, then enables and restarts `baldosa.service` and waits for each served app's health check through
   the gateway (up to 60 s each: `/auth/readyz`, `/tiles/api/readyz`, `/c/api/healthz`, else
   `/<app>/api/healthz`). On a failure it points `current` back, restarts on the old release and fails the
   job. A web `release` only switches `current`.
3. **Public check** of the same paths on `https://baldosa.app`.

A release that adds pages or wording also needs `ssh hetzner platform run cms seed` afterwards. It adds what is new and changes nothing that exists.

Migrations run when each app starts. To rebuild the whole bucket projection (e.g. after a fresh database),
on the VM: `platform run tiles admin publish --all`.

## One process (ADR-0040)

The switch from the `baldosa@<app>` units to `baldosa.service` is a one-off with its own runbook,
[One process](one-process.md): a normal `just release` installs everything but restarts nothing while the
old units run, then `platform one-process` switches over (and `platform one-process-rollback` goes back).

## One binary (ADR-0033)

The first deploy with one binary moves the VM over by itself: `platform config` runs
`one_binary_migration` ([`deploy.sh`](../../deploy.sh)), and every step checks whether it is still
needed, so it is safe on every deploy:

1. stops, disables and removes the old units (`identity`, `baldosa-api`, `todos`, `cms`, `store`,
   `messaging`): the apps are down until the release starts `baldosa@<app>`;
2. renames the OS user `baldosa` to `tiles`, and the databases and roles `baldosa` and `baldosa_staging` to
   `tiles` and `tiles_staging` (peer authentication follows the OS user), in `/root/platform-db-credentials`
   and in the backup's `BACKUP_DATABASES` too;
3. converts each `/etc/<app>/env` (Baldosa's was `/etc/baldosa/env`) into `/etc/baldosa/secrets/<app>.toml`
   (`BALDOSA_STORAGE__ENDPOINT` → `tiles.storage.endpoint`, `STORE_STRIPE__SECRET_KEY` →
   `store.stripe.secret_key`; empty values left out), after copying the env files to
   `/root/env-backup-<time>/`, then removes them;
4. removes the old binaries (`/opt/<app>`, and the old `/opt/baldosa`, which held Baldosa's own binary of the
   same name) and moves `/srv/www/baldosa` to `/srv/www/tiles`.

Afterwards: `platform status` listed only `baldosa@*` units, and `ls /etc/baldosa/secrets` one file per app
(both replaced since by ADR-0040's one unit and one file).
Once every VM has run it, delete `one_binary_migration` and its call in `config()`, and the backups in
`/root/env-backup-*` when nothing is missing.

## First deploy of ADR-0029 (content from the CMS)

Nothing to do by hand: the normal deploy sets it up, and every step is safe to run again.

1. The deploy of ADR-0029 filled in the CMS's storage keys (Baldosa's buckets, under `cms/`) and one shared
   secret per app (`cms.apps.tiles.secret` = `tiles.cms.secret`, `cms.apps.todos.secret` =
   `todos.cms.secret`); they are now in `/etc/baldosa/secrets.toml`.
2. The migrations drop the old listings, pictures, uploads and Finexito descriptions (a fresh start, agreed
   for this release).
3. Tiles ran a one-off start-up task, `2026-12-ads-from-the-cms` (recorded in table `warmups`), that rebuilt
   the wall and deleted the dropped listings' objects. Every environment has run it; it and its module
   were removed with ADR-0041 (the `warmups` table stays).

A missing secret never stops a service: that link is off and says so at start-up, and the work waits on the
bus until it is set (then restart the apps).

## First deploy of ADR-0041 (every queue is the bus)

The release drops tiles' `publish_jobs` and todos' `cms_deletions`; whatever they still held is not carried
over. Right after the release, rebuild the wall once:

```bash
platform run tiles admin publish --all
```

From then on publishing, tile-picture renders, the media cleanup and the deletion of task bodies in the CMS
are bus subscriptions: see the Bus admin section (`tiles.publisher`, `tiles.tile-images-render`,
`tiles.media-cleanup`, `todos.task-body-delete`).

## First deploy of ADR-0042 (zero cookies)

Everyone is signed out once. The binary, the gateway's configuration and every web build change together
(`just release` ships them all); open tabs need a reload. Rolling back the binary means rolling back the web
builds too, and the other way round.

## Configuration only (without Actions)

```bash
just deploy-config        # ssh alias `hetzner`; needs platform/ and landing/ committed
```

It copies `platform/` and `landing/` to `/opt/platform/src` and runs `platform config` and
`platform smoke`. Binaries and web builds are only built by the workflow (they must be built on Linux).

## Rollback

```bash
just rollback baldosa              # every app's binary; or tiles-web | store-web | landing | …; on the VM: platform rollback <release>
just vm-status                     # current release of each app
```

`rollback` points `current` at the previous release (kept in `<root>/.previous`) and restarts
`baldosa.service` (every app); running it again goes forward again. Older releases are in
`/opt/baldosa/releases/` and `/srv/www/<app>/releases/` (the newest five); to go further back, on the VM:
`ln -sfn releases/<sha> /opt/baldosa/current && systemctl restart baldosa`.

**Going back before v0.1.24** (`/` became the wall and the landing page moved to `/apps/`): roll back `landing` and
`tiles-web` together, or the wall's logo leads nowhere, and run `just deploy-config` from the old tag.

**If the bad release ran a migration**, the old code must be compatible with the new schema. Our rule —
*migrations are additive and backwards-compatible for one release* — makes this safe. If not, restore from
backup ([backup & restore](backup-restore.md)).

**Going back before scribe's sessions (v0.1.35 or older)**: first take `"scribe"` out of `[serve] apps` in
`/etc/baldosa/production.toml` on the VM, or no app starts ([scribe §8](../../../scribe/docs/scribe.md#8-in-production)).
This is an exception to the rule above: its migration 2 renames tables. Put it back with the next release.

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
