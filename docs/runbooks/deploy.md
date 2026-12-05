# Runbook · Deploy

Files: [`.github/workflows/deploy.yml`](../../.github/workflows/deploy.yml),
[`infra/platform/docker-compose.yml`](../../infra/platform/docker-compose.yml) (gateway, identity, tunnel,
backups) and [`infra/docker-compose.yml`](../../infra/docker-compose.yml) (Baldosa). One-time prerequisites
are in [server setup](server-setup.md) and the [platform runbook](platform.md).

## Normal deploy (push to `main`)

Pushing to `main` runs **deploy** whenever the push touches the server, the identity service, the web app,
contracts, `infra/platform/`, the Baldosa compose file or the images ([Infrastructure §6](../09-infrastructure.md#6-cicd));
docs-only pushes deploy nothing. To deploy regardless, push a tag (`git tag v0.1.0 && git push origin v0.1.0`)
or press *Run workflow* on **deploy** (on `main`; any other branch is refused). Then:

1. **deploy** runs the server and identity checks and, in parallel, compiles `baldosa` and `identity`
   natively (release, warm `rust-cache`) and builds `identity`, `baldosa-api` (both `--target prebuilt`:
   the binary copied onto the runtime base), `baldosa-web` (Vite base `/baldosa/`, API at `/baldosa/api`)
   and `baldosa-backup` for `linux/amd64` and pushes `:<git-sha>` to `ghcr.io/<owner>/`. The VM is only
   touched once the checks have passed too. (Untick *deploy* in a manual run to only build and push.)
2. It copies the platform compose file, Caddyfile and tunnel ingress to `/opt/platform/` and the Baldosa
   compose file to `/opt/baldosa/`, logs the VM in to ghcr.io with the job's token and runs:
   ```bash
   cd /opt/platform && export IDENTITY_TAG=<sha> BACKUP_TAG=<sha> \
     && docker compose pull identity backup && docker compose up -d --remove-orphans
   # caddy and cloudflared restart only when the Caddyfile or ingress changed (checksum in /opt/platform/.applied)
   cd /opt/baldosa && export API_TAG=<sha> WEB_TAG=<sha> \
     && docker compose pull api web && docker compose up -d --remove-orphans
   ```
   then logs out of ghcr.io again.
3. It checks `/auth/readyz`, `/baldosa/api/readyz` and `/baldosa/` through the gateway from inside the
   Caddy container on the VM, for up to 60 s, so the result does not depend on public DNS. Only when all
   succeed does it point `:latest` at the deployed `:<git-sha>` (no rebuild). It then tries the same paths
   on `https://ehsandar.dev` and only warns if they fail (until the apex points at the tunnel).

Migrations run automatically when the new API container starts.

To rebuild the whole bucket projection (e.g. after a fresh database), run on the VM:

```bash
cd /opt/baldosa && docker compose exec api baldosa admin publish --all
```

## Deploy from a laptop (fallback, without GitHub Actions)

If Actions is unavailable, deploy the committed `HEAD` straight to the VM:

```bash
just deploy-vm            # ssh alias `hetzner` by default; `just deploy-vm <host>` otherwise
```

It copies the sources to `/opt/baldosa/src`, builds `identity`, `baldosa-api`, `baldosa-web` and
`baldosa-backup` tagged `<short-sha>` natively on the VM (a BuildKit container capped at 2.2 GB, low CPU
priority), copies the compose files, Caddyfile and tunnel ingress, runs `docker compose up -d` in
`/opt/platform` and `/opt/baldosa` with the local image names and tags on the command line (`.env` files are
left alone) and waits up to 90 s for `https://ehsandar.dev/baldosa/api/readyz`. A first build
takes around 10–15 minutes; later ones reuse the BuildKit cache. A later bare `docker compose up -d` goes back
to `.env`'s GHCR `:latest`.

Rollback to an image built this way:
`ssh hetzner 'cd /opt/baldosa && API_IMAGE=baldosa-api API_TAG=<short-sha> docker compose up -d api'`.

## Manual deploy of a specific version

```bash
ssh <user>@<server> 'cd /opt/baldosa && API_TAG=<git-sha> docker compose up -d api'
ssh <user>@<server> 'cd /opt/baldosa && WEB_TAG=<git-sha> docker compose up -d web'
```

Images of earlier deploys stay on the VM (only dangling images are pruned). An image that is no longer there
must be pulled, which needs a temporary `docker login ghcr.io` with a read-only token (`read:packages`)
followed by `docker logout ghcr.io`.

(`docker-compose.yml` uses `image: ${API_IMAGE}:${API_TAG:-latest}`, with `API_IMAGE=ghcr.io/<owner>/baldosa-api`
in `.env`.) A later bare `docker compose up -d` goes back to `:latest`, which is the last image the deploy
workflow deployed successfully (it is never moved to an image that failed its smoke test).

## Rollback

1. Find the last good SHA (GitHub Actions history, or `docker image ls` on the VM).
2. Deploy it manually as above.
3. **If the bad release ran a migration**, the old code must be compatible with the new schema. Our rule —
   *migrations are additive and backwards-compatible for one release* — makes this safe. If not, restore from
   backup (see [backup & restore](backup-restore.md)).
4. Web rollback: the same, with `WEB_TAG=<git-sha> docker compose up -d web`.
5. Identity rollback: `cd /opt/platform && IDENTITY_TAG=<git-sha> docker compose up -d identity` (same
   migration rule; its database is `identity`).

## Local checks before a release

```bash
just docker-build      # the API image builds from server/Dockerfile (SQLX_OFFLINE)
just prod-config       # the production compose file validates with placeholder values
just backup-rehearse   # backup → MinIO → restore → identical row counts
```

## Migration rules (expand / contract)

- Release N: add new columns/tables (nullable or with defaults); code writes both old and new.
- Release N+1: code reads new only.
- Release N+2: drop old columns.
