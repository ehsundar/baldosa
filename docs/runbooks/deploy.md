# Runbook · Deploy

## Normal deploy (automatic)

Merging to `main` triggers CI:

1. Checks (fmt, clippy, tests, tsc, lint).
2. Builds `ghcr.io/<owner>/baldosa-api:<git-sha>` and tags it `latest`.
3. Exports the web app and deploys the static assets.
4. SSHes to the VM and runs:
   ```bash
   cd /opt/baldosa && docker compose pull api && docker compose up -d api
   ```
5. Polls `https://baldosa-api.ehsandar.dev/readyz` for up to 60 s; fails the job if not ready.

Migrations run automatically when the new container starts.

## Manual deploy of a specific version

```bash
ssh deploy@<server> 'cd /opt/baldosa && API_TAG=<git-sha> docker compose up -d api'
```

(`docker-compose.yml` uses `image: ghcr.io/<owner>/baldosa-api:${API_TAG:-latest}`.)

## Rollback

1. Find the last good SHA (GitHub Actions history).
2. Deploy it manually as above.
3. **If the bad release ran a migration**, the old code must be compatible with the new schema. Our rule —
   *migrations are additive and backwards-compatible for one release* — makes this safe. If not, restore from
   backup (see [backup & restore](backup-restore.md)).
4. Web rollback: redeploy the previous static build from the hosting dashboard (deployments are kept).

## Migration rules (expand / contract)

- Release N: add new columns/tables (nullable or with defaults); code writes both old and new.
- Release N+1: code reads new only.
- Release N+2: drop old columns.
