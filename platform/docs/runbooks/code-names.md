# Runbook · Code names `tiles` and `todos` in production (one-off, ADR-0038)

[ADR-0038](../../../docs/adr/0038-code-names-apart-from-product-labels.md) renames the tile wall's ids
and URLs from `baldosa` to `tiles`, and Finexito's everything from `finexito` to `todos`. The code and
its migrations do most of it on the first start of the new release. This runbook does what they cannot:
the database role, schema and OS user `finexito`, the secrets' keys, the static site and the old unit.
**Run on 2026-12-20** (release `90a032b`), as written below; what differed is noted in each step. Nothing here is needed in
development (`just db-roles` renames the dev role and schema; `just migrate` does the rest).

What the release changes by itself (forward migrations, on start): identity's roles (`baldosa.admin` →
`tiles.admin`, `finexito.admin` → `todos.admin`) and stored app ids; the CMS's spaces (`baldosa` → `tiles`
at `/tiles`, `finexito` → `todos` at `/todos`), templates (`tiles.ad`, `todos.task-body`) and messaging
copy; the store's subscriber (`tiles`), plan (`tiles-passes`), revisions, order lines, grant events, holds
and imported vouchers; messaging's templates and apps; the bus's `finexito.*` subscriptions, schedules and
topics; Baldosa's rejected grants. Caddy then serves `/tiles/` and `/todos/`; `/baldosa/` and `/finexito/`
are gone (no redirects: no real users).

## 0. Before

- A fresh backup: `systemctl start platform-backup` and check `journalctl -u platform-backup` (dump of
  `baldosa` uploaded). Note its key for a restore.
  The bucket lock refuses a second upload on the same day (409), so after the nightly run take a local
  dump instead: `sudo -u postgres pg_dump -Fc baldosa > /var/backups/code-names/baldosa-before-adr-0038.dump`
  (directory mode 700). On 2026-12-20 that dump is the way back.
- The release to deploy is built and checked (`RELEASE_ONLY=build just release`), from the commit with
  ADR-0038.

## 1. Stop the apps

Grant events and messages must not move while their names change.

```bash
for a in identity tiles finexito cms store messaging bus; do systemctl stop "baldosa@$a"; done
systemctl disable baldosa@finexito
```

## 2. The OS user, role and schema `finexito` → `todos`

The OS user is the database role (peer authentication), so both are renamed; the schema keeps its tables
and its migrations' record.

```bash
usermod -l todos finexito && groupmod -n todos finexito
# The new commit's platform/postgres/, copied from the laptop first:
#   scp -r platform/postgres hetzner:/root/code-names-postgres
cd /root/code-names-postgres
bash -c '
  set -euo pipefail
  log() { printf "code-names: %s\n" "$*" >&2; }
  psql_root() { sudo -u postgres psql -X -q -v ON_ERROR_STOP=1 "$@"; }
  source ./platform-db.sh
  rename_platform_app baldosa "" finexito todos
  rename_platform_app baldosa_staging _staging finexito todos
  ensure_platform_db baldosa "" todos                 # search_path, grants
  ensure_platform_db baldosa_staging _staging todos   # if baldosa_staging exists
'
cd / && rm -rf /root/code-names-postgres
```

Check: `sudo -u todos psql baldosa -c 'SELECT count(*) FROM _sqlx_migrations'` answers (the release adds the rest; 2 before it on 2026-12-20), and
`sudo -u postgres psql baldosa -Atc "SELECT nspname FROM pg_namespace WHERE nspname IN ('finexito','todos')"`
prints only `todos`. The owner's pgAdmin connection and `/root/platform-db-credentials` still say
`finexito`: update them by hand.

## 3. Secrets: file and keys

```bash
cd /etc/baldosa/secrets
mv finexito.toml todos.toml && sed -i 's/^finexito\./todos./' todos.toml && chown root:todos todos.toml
sed -i 's/^identity\.apps\.baldosa\./identity.apps.tiles./' identity.toml
sed -i 's/^cms\.apps\.baldosa\./cms.apps.tiles./; s/^cms\.apps\.finexito\./cms.apps.todos./' cms.toml
sed -i 's/^store\.subscribers\.baldosa\./store.subscribers.tiles./' store.toml
grep -rn 'baldosa\.\|finexito' . || echo "no old keys left"
```

(`messaging.apps.baldosa.secret` is an obsolete link; `platform config` removes it.)

## 3b. Baldosa's objects into the folder `tiles/` (ADR-0039)

The release reads and writes `baldosa-public` and `baldosa-private` under `tiles/` only, and clients
fetch `https://baldosa-cdn.ehsandar.dev/tiles/…`. Copy what Baldosa wrote at the root (never `cms/`)
server-side, with the R2 key from `tiles.toml` (nothing is printed or written to disk):

```bash
k() { sed -n "s/^tiles\.storage\.$1 = \"\(.*\)\"$/\1/p" /etc/baldosa/secrets/tiles.toml; }
export RCLONE_CONFIG_R2_TYPE=s3 RCLONE_CONFIG_R2_PROVIDER=Cloudflare \
  RCLONE_CONFIG_R2_ENDPOINT="$(k endpoint)" RCLONE_CONFIG_R2_ACCESS_KEY_ID="$(k access_key_id)" \
  RCLONE_CONFIG_R2_SECRET_ACCESS_KEY="$(k secret_access_key)" RCLONE_CONFIG_R2_NO_CHECK_BUCKET=true
for b in baldosa-public baldosa-private; do
  rclone copy "r2:$b" "r2:$b/tiles" --exclude 'cms/**' --exclude 'tiles/**' --metadata --checksum -v
done
rclone lsf -R --files-only r2:baldosa-public/tiles | grep -c . ; rclone cat r2:baldosa-public/tiles/world.json | head -c 200
```

(`rclone` is in the backup image if the VM has none; `--metadata` keeps `Content-Type` and
`Cache-Control`.) The root copies stay until step 5 passes; then delete them:
`rclone delete r2:baldosa-public --exclude 'cms/**' --exclude 'tiles/**'` (and the same for
`baldosa-private`). Apply the per-folder lifecycle rules from the laptop with `just r2-apply`.
On 2026-12-20 the root held only `world.json` (the private bucket was empty); it was copied, and
`just r2-apply` applied the rules. The root `world.json` is still there, for the owner to delete.

## 4. Static site, old unit, configuration and release

```bash
[ -d /srv/www/finexito ] && mv /srv/www/finexito /srv/www/todos
rm -rf '/etc/systemd/system/baldosa@finexito.service.d'
systemctl daemon-reload
```

Then from the laptop, on the commit with ADR-0038: `RELEASE_ONLY=deploy just release` (it runs
`platform config`, which installs the Caddyfile with `/tiles` and `/todos`, the units with
`baldosa@todos.service.d`, `production.toml` with `[todos]`, then releases the binary and the web builds
— `todos-web` into `/srv/www/todos` — and starts every app; each runs its migrations on start).

## 5. Check

- `platform status`: every unit active, including `baldosa@todos`; `baldosa@finexito` is not listed.
- `curl -sf https://ehsandar.dev/tiles/api/readyz` and `https://ehsandar.dev/todos/api/healthz`; open
  `/tiles/`, `/todos/`, `/admin/` (every section shows), the store's `/store/plans/tiles-passes`.
- `sudo -u identity psql baldosa -Atc "SELECT DISTINCT role FROM user_roles"`: no `baldosa.*` or
  `finexito.*` left. `sudo -u cms psql baldosa -Atc 'SELECT id, base_path FROM spaces'`: `tiles`, `todos`.
- Admin site → Bus: subscriptions `todos.*`, none `finexito.*`, nothing dead.
- The wall at `/tiles/` loads `world.json`, chunks and pictures from `https://baldosa-cdn.ehsandar.dev/tiles/…` (browser network tab); then delete the root copies (step 3b).

## Going back

Before anything is written on the new names, restore step 0's backup ([Backup & restore](backup-restore.md)),
rename the OS user back (`usermod -l finexito todos && groupmod -n finexito todos`), undo step 3's `sed`
and `mv`, and `platform rollback baldosa` plus the web builds.
