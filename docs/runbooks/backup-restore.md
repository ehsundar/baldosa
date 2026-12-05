# Runbook · Backup & restore

Files: [`infra/backup/`](../../infra/backup/) — `Dockerfile` (Alpine, `pg_dump` 17, `rclone`, non-root),
`entrypoint.sh` (scheduler and subcommands), `backup.sh` (dump, upload, prune), `restore.sh`,
`rehearse.sh` (local rehearsal). The `backup` service in [`infra/platform/docker-compose.yml`](../../infra/platform/docker-compose.yml) (every database on the host PostgreSQL; production restores: [platform runbook](platform.md))
runs the image `ghcr.io/<owner>/baldosa-backup`, pushed by the deploy workflow.

## What is backed up

| Data | How | Where | Retention |
|---|---|---|---|
| PostgreSQL | `pg_dump -Fc` daily at `BACKUP_TIME_UTC` (03:00) by the `backup` container; archive verified with `pg_restore --list` before upload | `baldosa-backups` `pg/<db>/YYYY/MM/DD.dump`, one per database in `BACKUP_DATABASES` (platform stack, [platform runbook](platform.md)) | 30 daily + 12 monthly (first of month), pruned after each successful backup; the newest dump is never pruned; bucket lifecycle deletes anything older than 400 days |
| Image originals | Objects in R2 (Cloudflare-durable); variants can be regenerated from them | `baldosa-private` `originals/…` | While referenced + 30 days |
| Image variants | Immutable objects in R2; re-creatable from originals | `baldosa-public` `i/…` | While referenced + 30 days |
| Published documents | Not backed up — regenerated from the database with `baldosa admin publish --all` (after a database restore) or `--restore-missing` (objects lost from the bucket) | `baldosa-public` | — |
| Config | `/opt/baldosa/.env` | Password manager (manual copy after each change) | — |
| VM | Hetzner snapshot weekly | Hetzner | 4 |

## Backup container commands

Run on the VM from `/opt/baldosa` as `docker compose run --rm backup <command>`:

| Command | Does |
|---|---|
| `schedule` | (the service's default) sleep until `BACKUP_TIME_UTC`, back up, repeat |
| `backup` | one backup now: dump, verify, upload (same-day re-runs overwrite that day's object), prune |
| `prune [--dry-run]` | apply the retention policy only |
| `list` | list the dumps in the bucket |
| `fetch KEY DEST` | download one dump, e.g. `fetch pg/2026/12/24.dump /backups/restore.dump` |
| `restore SOURCE [--target-db NAME] [--yes]` | drop + recreate the database, `pg_restore --no-owner --no-acl --exit-on-error`, print row counts; `SOURCE` is a bucket key or a file path; refuses to drop an existing database without `--yes` |
| `row-counts [DB]` | exact row count of every table |

The service's healthcheck turns **unhealthy** when there has been no successful backup for 26 h
(`BACKUP_MAX_AGE_SECS`), so `docker compose ps` shows a failing nightly job.

## Verify backups (monthly)

1. `docker compose run --rm backup list` — last night's object exists and is non-trivial in size.
2. Perform a restore rehearsal (below) into a throwaway local database.

## Restore (production) [human]

> Stop writes first so nothing is lost or duplicated.

1. Stop the API:
   ```bash
   cd /opt/baldosa && docker compose stop api
   ```
2. Restore the chosen dump into the live database (the backup container has the R2 credentials and
   `pg_restore` 17; `--yes` confirms dropping `baldosa`):
   ```bash
   docker compose run --rm backup list
   ```
   ```bash
   docker compose run --rm backup restore pg/2026/12/24.dump --yes
   ```
   It prints the restored row counts; compare them with your expectations.
3. Start the API (migrations newer than the dump apply automatically):
   ```bash
   docker compose start api
   ```
4. Republish the bucket so it matches the restored database (new versions are numbered above every
   key already in the bucket, so nothing written after the dump is overwritten):
   ```bash
   docker compose exec api baldosa admin publish --all
   ```
5. Check `/readyz`, open the wall, check your wallet balance.
6. Run the ledger consistency check — it must report zero mismatches (from M3):
   ```bash
   docker compose exec api baldosa admin check-ledger
   ```

## Restore rehearsal (local)

```bash
just infra-up && just backup-rehearse
```

Builds the backup image, records exact per-table row counts of the dev database (compose project
`baldosa`), runs `backup` against it with local MinIO as the S3 target (bucket `baldosa-backups`, created if
missing), starts a throwaway `postgres:17` container, runs `restore` from MinIO into it, lists the applied
migrations and diffs the row counts. Everything it starts is removed on exit; the dev database is only read.

To rehearse a **production** dump locally, export read credentials for `baldosa-backups`
(`R2_BACKUP_ENDPOINT`, `R2_BACKUP_PROVIDER=Cloudflare`, `R2_BACKUP_ACCESS_KEY_ID`,
`R2_BACKUP_SECRET_ACCESS_KEY`) in your shell — never in a file in the repository — and run
`just backup-rehearse pg/2026/12/24.dump`: it fetches, restores and prints counts (there is no source to
diff against). Then, from M3, point a local API at the scratch database and run `baldosa admin check-ledger`.

### Rehearsal log

| Date | Source | Result |
|---|---|---|
| 2026-11-30 | Dev database (migration 0001 only: `_sqlx_migrations` 1 row, `users` 0, `sessions` 0, `_sqlx_test.databases` 0) → MinIO `pg/2026/11/30.dump` (8 KB, 21 archive entries) → throwaway `postgres:17` | **Passed**: 4 tables, identical counts, migration 1 present |
| 2026-11-30 | Throwaway copy of the dev schema filled with 25,000 users + 50,000 sessions (`REHEARSAL_SOURCE_HOST`, `BACKUP_PREFIX=rehearsal-synthetic`) → MinIO (5.1 MB dump) → throwaway `postgres:17` | **Passed**: 75,001 rows, identical counts; dump + upload + restore ≈ 3 s |
| 2026-11-30 | Production compose file run locally with `.env.production.example`-derived values and local images (no cloudflared): `pg_dump` inside `backup`, `api` stopped, `restore … ` without `--yes` refused, with `--yes` restored, `api` restarted healthy | **Passed** |
| 2026-11-30 | Retention: synthetic objects dated 2024-06-01 … 2026-11-30 under a test prefix, `prune --dry-run` then `prune` | **Passed**: kept 2026-11-01 … 2026-11-30 dailies and 2025-12-01, 2026-01-01, 2026-10-01, 2026-11-01 monthlies; a lone old dump (newest) is kept; non-dump objects ignored |
