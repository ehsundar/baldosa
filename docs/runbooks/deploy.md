# Runbook · Deploy

Files: [`.github/workflows/deploy.yml`](../../.github/workflows/deploy.yml) (API + backup images, VM),
[`infra/docker-compose.yml`](../../infra/docker-compose.yml). One-time prerequisites (VM, secrets, Cloudflare)
are in [server setup](server-setup.md); until they exist both workflows fail at their deploy step by design.

## Normal deploy (push to `main`)

Pushing to `main` runs **deploy** whenever the push touches the server, the web app, contracts, compose, the
tunnel ingress or the images ([Infrastructure §6](../09-infrastructure.md#6-cicd)); docs-only pushes deploy
nothing. To deploy regardless, push a tag (`git tag v0.1.0 && git push origin v0.1.0`) or press *Run workflow*
on **deploy** (on `main`; any other branch is refused). Then:

1. **deploy** runs the server checks (`server.yml`), then builds `ghcr.io/<owner>/baldosa-api`,
   `ghcr.io/<owner>/baldosa-web` (the web app, built with the production `VITE_API_BASE_URL`) and
   `ghcr.io/<owner>/baldosa-backup` for `linux/amd64` and pushes `:<git-sha>`. (Untick *deploy* in a
   manual run to only build and push.)
2. It copies `infra/docker-compose.yml` and the tunnel ingress to `/opt/baldosa/` and, over SSH (host key
   pinned by `SSH_KNOWN_HOSTS`), logs the VM in to ghcr.io with the job's token and runs:
   ```bash
   cd /opt/baldosa && export API_TAG=<git-sha> BACKUP_TAG=<git-sha> WEB_TAG=<git-sha> \
     && docker compose pull api backup web && docker compose up -d --remove-orphans && docker image prune -f
   ```
   then logs out of ghcr.io again.
3. It polls `https://baldosa-api.ehsandar.dev/readyz` and `https://baldosa.ehsandar.dev/healthz` for up to
   60 s and fails the job if either is not ready. Only when both succeed does it point `:latest` at the
   deployed `:<git-sha>` (no rebuild).

When `infra/cloudflared/config.yml` changed, the job also restarts `cloudflared` (compose does not notice a
changed mounted file; the applied checksum is kept in `/opt/baldosa/cloudflared/.applied`).

Migrations run automatically when the new API container starts.

**After deploying M2** (the first release that publishes pre-built tile sheets,
`l/{id}/r{rev}.bui-1.json`), rebuild the bucket projection once so listings published before M2 get their
sheet:

```bash
# on the VM
cd /opt/baldosa && docker compose exec api baldosa admin publish --all
```

Until then the web shows a minimal native sheet for those tiles ([Published content §4](../13-published-content.md#4-server-driven-ui-on-static-files)).
The same release renames the production session cookie to `__Host-baldosa_session` when
`BALDOSA_AUTH__SESSION_COOKIE_DOMAIN` is unset, which signs web users out once.

## Deploy from a laptop (fallback, without GitHub Actions)

If Actions is unavailable, deploy the committed `HEAD` straight to the VM:

```bash
just deploy-vm            # ssh alias `hetzner` by default; `just deploy-vm <host>` otherwise
```

It copies `server/` and `infra/backup/` to `/opt/baldosa/src`, builds `baldosa-api:<short-sha>` and
`baldosa-backup:<short-sha>` natively on the VM (a BuildKit container capped at 2.2 GB, low CPU priority: the
host is shared), copies the compose file and tunnel ingress, runs `docker compose up -d` with the local image
names and tags on the command line (`.env` is left alone) and waits up to 90 s for `/readyz`. A first build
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
