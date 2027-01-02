# Runbook · Backup & restore

Files: [`platform/backup/`](../../backup) — `entrypoint.sh` (subcommands), `backup.sh` (dump,
upload, prune), `restore.sh`, `lib.sh`, `rehearse.sh` (local rehearsal) and a `Dockerfile` used only by the
rehearsal. In production the scripts run natively: [`platform-backup.timer`](../../systemd/platform-backup.timer)
starts [`platform-backup.service`](../../systemd/platform-backup.service) every day at 03:00 UTC, as
the OS user `backup` over the Unix socket (`peer` → role `backup`, `pg_read_all_data`), with the R2 settings
from `/etc/platform/backup.env` ([ADR-0019](../../../docs/adr/0019-native-processes-one-caddy-monorepo.md)).

## What is backed up

| Data | How | Where | Retention |
|---|---|---|---|
| PostgreSQL | `pg_dump -Fc` daily at 03:00 UTC by `platform-backup.service`; archive verified with `pg_restore --list` before upload | `baldosa-backups` `pg/<db>/YYYY/MM/DD.dump`, one per database in `BACKUP_DATABASES`: `baldosa`, every app's schema and the bus in one dump (until the ADR-0034 cut-over, [platform runbook §9](platform.md#9-one-off-one-database-the-adr-0034-cut-over), one per app's database) | 30 daily + 12 monthly (first of month), pruned after each successful backup; the newest dump is never pruned; bucket lifecycle deletes anything older than 400 days. The bucket lock refuses to overwrite a day's object, so only the first run of a day succeeds |
| Image originals | Objects in R2 (Cloudflare-durable); variants can be regenerated from them | `baldosa-private` `originals/…` | While referenced + 30 days |
| Image variants | Immutable objects in R2; re-creatable from originals | `baldosa-public` `i/…` | While referenced + 30 days |
| Published documents | Not backed up — regenerated from the database with `baldosa tiles admin publish --all` (after a database restore) or `--restore-missing` (objects lost from the bucket) | `baldosa-public` | — |
| Config | `/etc/baldosa/secrets.toml`, `/etc/cloudflared/env`, `/etc/platform/backup.env` | Password manager (manual copy after each change) | — |
| VM | Hetzner snapshot weekly | Hetzner | 4 |

## Commands (on the VM)

```bash
systemctl list-timers platform-backup.timer       # next and last run
journalctl -u platform-backup -n 50               # what the last run did
systemctl start platform-backup                   # one backup now (fails if today's objects already exist)
```

The bucket subcommands of the scripts need only the R2 settings, so run them as root with that file loaded:

```bash
r2() { (set -a; . /etc/platform/backup.env; BACKUP_WORK_DIR=/tmp /opt/platform/backup/entrypoint.sh "$@"); }
r2 list                                           # every dump (pg/<db>/YYYY/MM/DD.dump)
r2 prune --dry-run                                # what the retention policy would delete
r2 fetch pg/tiles/2026/12/24.dump /tmp/tiles.dump   # before 2026-12-18: pg/baldosa/…
```

A failed run shows as a failed unit (`systemctl --failed`); alerting on it is a follow-up.

## Verify backups (monthly)

1. `r2 list` (above) — last night's objects exist for every database and are non-trivial in size.
2. Perform a restore rehearsal (below) into a throwaway local database.

## Restore (production) [human]

> Stop writes first so nothing is lost or duplicated. One database, `baldosa`, holds every app's schema
> and the bus ([ADR-0034](../../../docs/adr/0034-one-database-schema-per-app.md)): restore **one app's schema**
> (`pg_restore -n <app>`) when only that app is wrong, or the whole database. Example: `tiles`; the same
> for any app. Every app runs in one process (`baldosa.service`, ADR-0040), so stopping it stops them all
> for the restore. Dumps before the cut-over ([platform runbook §9](platform.md#9-one-off-one-database-the-adr-0034-cut-over))
> are per app (`pg/<app>/…`), with the app's tables in `public`: restore those as that runbook copies them.

1. Fetch the dump and stop the apps:
   ```bash
   r2 fetch pg/baldosa/2026/12/24.dump /tmp/baldosa.dump
   systemctl stop baldosa
   ```
2. Replace the app's schema with the dump's, **as its own role**, so the app still owns every object
   (its messages on the bus stay as they are now; the bus is restored only with the whole database):
   ```bash
   sudo -u postgres psql -X -v ON_ERROR_STOP=1 -d baldosa -c "DROP SCHEMA tiles CASCADE"
   sudo -u postgres pg_restore --no-owner --no-acl --role=tiles --exit-on-error -n tiles -d baldosa /tmp/baldosa.dump
   /opt/platform/src/platform/postgres/setup-host.sh   # re-applies ownership, CONNECT and search paths
   rm /tmp/baldosa.dump
   ```
   The whole database instead (the apps already stopped), `dropdb --force baldosa`,
   run `setup-host.sh` (it recreates `baldosa`, its schemas and the bus's), drop each empty schema it made,
   `pg_restore --exit-on-error -d baldosa` as `postgres` (owners as in the dump), `setup-host.sh` again,
   then start every app.
3. Start the apps (migrations newer than the dump apply automatically) and republish the bucket so it matches
   the restored database (new versions are numbered above every key already in the bucket, so nothing
   written after the dump is overwritten):
   ```bash
   systemctl start baldosa
   platform run tiles admin publish --all
   ```
4. Check `platform smoke`, open the wall, check your wallet balance (it comes from the store; restore the
   store's schema the same way if coins look wrong, and run its wallet check in the store admin). Dead or
   stuck deliveries after a restore are in the admin site's Bus section.

## Restore rehearsal (local)

```bash
just infra-up && just backup-rehearse
```

Builds the backup image (local only), records exact per-table row counts of the dev database (compose project
`baldosa`), runs `backup` against it with local MinIO as the S3 target (bucket `baldosa-backups`, created if
missing), starts a throwaway `postgres:17` container, runs `restore` from MinIO into it, lists the applied
migrations and diffs the row counts. Everything it starts is removed on exit; the dev database is only read.

To rehearse a **production** dump locally, export read credentials for `baldosa-backups`
(`R2_BACKUP_ENDPOINT`, `R2_BACKUP_PROVIDER=Cloudflare`, `R2_BACKUP_ACCESS_KEY_ID`,
`R2_BACKUP_SECRET_ACCESS_KEY`) in your shell — never in a file in the repository — and run
`just backup-rehearse pg/baldosa/2026/12/24.dump`: it fetches, restores and prints counts (there is no source to
diff against).

### Rehearsal log

| Date | Source | Result |
|---|---|---|
| 2026-11-30 | Dev database (migration 0001 only: `_sqlx_migrations` 1 row, `users` 0, `sessions` 0, `_sqlx_test.databases` 0) → MinIO `pg/2026/11/30.dump` (8 KB, 21 archive entries) → throwaway `postgres:17` | **Passed**: 4 tables, identical counts, migration 1 present |
| 2026-11-30 | Throwaway copy of the dev schema filled with 25,000 users + 50,000 sessions (`REHEARSAL_SOURCE_HOST`, `BACKUP_PREFIX=rehearsal-synthetic`) → MinIO (5.1 MB dump) → throwaway `postgres:17` | **Passed**: 75,001 rows, identical counts; dump + upload + restore ≈ 3 s |
| 2026-11-30 | Production compose file run locally with `.env.production.example`-derived values and local images (no cloudflared): `pg_dump` inside `backup`, `api` stopped, `restore … ` without `--yes` refused, with `--yes` restored, `api` restarted healthy | **Passed** |
| 2026-11-30 | Retention: synthetic objects dated 2024-06-01 … 2026-11-30 under a test prefix, `prune --dry-run` then `prune` | **Passed**: kept 2026-11-01 … 2026-11-30 dailies and 2025-12-01, 2026-01-01, 2026-10-01, 2026-11-01 monthlies; a lone old dump (newest) is kept; non-dump objects ignored |
| 2027-01-02 | **Production**: `pg/baldosa/2027/01/02.dump` from R2 (14 MB) → throwaway PostgreSQL 17 cluster on the VM (own data directory and socket, no TCP), owners as in the dump | **Passed**: 145 tables, 443,455 rows; identical to production except `bus.messages`, `bus.deliveries` and `bus.attempts`, which had grown since 03:00; restore ≈ 10 s |
