# Runbook · Deploy

Files: [`.github/workflows/deploy.yml`](../../.github/workflows/deploy.yml),
[`platform/deploy.sh`](../../platform/deploy.sh) (runs on the VM; there it is the command `platform`),
[`platform/caddy/Caddyfile`](../../platform/caddy/Caddyfile), [`platform/systemd/`](../../platform/systemd/),
[`finexito/compose.yml`](../../finexito/compose.yml). Layout and reasons: [Infrastructure](../09-infrastructure.md),
[ADR-0019](../adr/0019-native-processes-one-caddy-monorepo.md). One-time prerequisites: [server setup](server-setup.md).

## Normal deploy (push to `main`)

Pushing to `main` runs **deploy** whenever the push touches Baldosa's server, web app or contracts,
`identity/`, `platform/`, `finexito/`, `landing/` or the workflows ([Infrastructure §6](../09-infrastructure.md#6-cicd));
docs-only pushes deploy nothing. To deploy regardless: `just deploy` (runs the workflow on `main`), a `v*` tag,
or *Run workflow* in the Actions tab (any branch other than `main` is refused). Then:

1. **Checks and builds, in parallel.** The server, identity and web checks run; `baldosa` and `identity`
   compile natively (release, warm `rust-cache`) into `baldosa-api.tar.gz` and `identity.tar.gz`; the web
   app builds (Vite base `/baldosa/`, API at `/baldosa/api`) into `baldosa-web.tar.gz`. Nothing touches the
   VM until all of them are green.
2. **One bundle to the VM.** `platform/`, `finexito/`, `landing/` and the tarballs are copied to
   `/opt/platform/src` (replaced whole), and the job runs there:
   ```bash
   platform config /opt/platform/src           # gateway, tunnel, units, backup scripts, Finexito
   platform release identity    <sha> identity.tar.gz
   platform release baldosa-api <sha> baldosa-api.tar.gz
   platform release baldosa-web <sha> baldosa-web.tar.gz
   platform release landing     <sha> landing.tar.gz
   platform smoke                              # /auth/readyz, /baldosa/api/readyz, /baldosa/, / via the gateway
   ```
   `config` reloads Caddy only when the Caddyfile changed (after `caddy validate`), restarts cloudflared and
   the services only when their unit or ingress changed, and brings Finexito's containers to the pinned tag.
   Each `release` unpacks into `releases/<sha>`, points `current` at it, restarts the service and waits for
   its health check (up to 60 s); on failure it points `current` back, restarts the old release and fails the
   job.
3. **Public check** of the same paths on `https://ehsandar.dev`.

Migrations run when the new `baldosa-api` / `identity` starts. To rebuild the whole bucket projection (e.g.
after a fresh database), on the VM: `platform run baldosa-api admin publish --all`.

## Configuration only (without Actions)

```bash
just deploy-config        # ssh alias `hetzner`; needs platform/, finexito/, landing/ committed
```

It copies `platform/`, `finexito/` and `landing/` to `/opt/platform/src` and runs `platform config` and
`platform smoke`. Binaries and web builds are only built by the workflow (they must be built on Linux).

## Finexito

Its images come from the Finexito repository and are public on GHCR. To deploy another build, change the
default of `FINEXITO_TAG` in `finexito/compose.yml` and push (or `just deploy-config`). Its settings and
secrets are in `/opt/finexito/.env`; after changing them: `cd /opt/finexito && docker compose up -d`.

## Rollback

```bash
just rollback baldosa-api          # or identity | baldosa-web | landing; on the VM: platform rollback <app>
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
just caddy-check       # both Caddyfiles and Finexito's compose file validate
just backup-rehearse   # backup → MinIO → restore → identical row counts
```

## Migration rules (expand / contract)

- Release N: add new columns/tables (nullable or with defaults); code writes both old and new.
- Release N+1: code reads new only.
- Release N+2: drop old columns.
