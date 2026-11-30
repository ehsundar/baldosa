# Runbook · Backup & restore

## What is backed up

| Data | How | Where | Retention |
|---|---|---|---|
| PostgreSQL | `pg_dump -Fc` nightly at 03:00 UTC by the `backup` container | `r2://baldosa-backups/pg/YYYY/MM/DD.dump` | 30 daily, 12 monthly (first of month) |
| Image originals | Objects in R2 (Cloudflare-durable); variants can be regenerated from them | `baldosa-private` `originals/…` | While referenced + 30 days |
| Image variants | Immutable objects in R2; re-creatable from originals | `baldosa-public` `i/…` | While referenced + 30 days |
| Published documents | Not backed up — regenerated from the database with `baldosa admin publish --all` | `baldosa-public` | — |
| Config | `/opt/baldosa/.env` | Password manager (manual copy after each change) | — |
| VM | Hetzner snapshot weekly | Hetzner | 4 |

## Verify backups (monthly)

1. List the bucket and check last night's object exists and is non-trivial in size.
2. Perform a restore rehearsal (below) into a throwaway local database.

## Restore

> Stop writes first so nothing is lost or duplicated.

1. Stop the API:
   ```bash
   cd /opt/baldosa && docker compose stop api
   ```
2. Download the chosen dump to the VM (via the backup container, which has the R2 credentials):
   ```bash
   docker compose run --rm backup fetch pg/2026/12/24.dump /backups/restore.dump
   ```
3. Recreate the database and restore:
   ```bash
   docker compose exec postgres dropdb -U baldosa baldosa
   ```
   ```bash
   docker compose exec postgres createdb -U baldosa baldosa
   ```
   ```bash
   docker compose exec -T postgres pg_restore -U baldosa -d baldosa --no-owner < /opt/baldosa/backups/restore.dump
   ```
4. Start the API (migrations newer than the dump apply automatically):
   ```bash
   docker compose start api
   ```
5. Republish the bucket so it matches the restored database:
   ```bash
   docker compose exec api baldosa admin publish --all
   ```
6. Check `/readyz`, open the wall, check your wallet balance.
7. Run the ledger consistency check — it must report zero mismatches:
   ```bash
   docker compose exec api baldosa admin check-ledger
   ```

## Restore rehearsal (local)

```bash
just restore-rehearsal pg/2026/12/24.dump
```

Downloads the dump, restores into a fresh local container, runs migrations and the ledger check, prints row counts.
