# Runbook · One process in production (one-off, ADR-0040)

[ADR-0040](../../../docs/adr/0040-one-process-in-production.md) replaces the units `baldosa@<app>` (one
process, OS user and secrets file per app) with one unit, `baldosa.service`: `baldosa serve` as the OS user
`baldosa`, every app in `[serve] apps` of `/etc/baldosa/production.toml`, each still logging in to
PostgreSQL as its own role through the peer map `baldosa`. This runbook switches the VM over once, and
says how to go back. Nothing here is needed in development.

What changes on the VM, and what does not:

| | Before | After |
|---|---|---|
| Unit | `baldosa@identity`, `@tiles`, `@todos`, `@cms`, `@store`, `@bus` (and `@messaging` if it was ever started) | `baldosa.service` |
| OS user | one per app | `baldosa` (the old users stay until §5) |
| Database login | peer: OS user = role | peer map `baldosa` (`pg_ident.conf`): OS user `baldosa` as each app's role; every OS user still as its own role |
| Secrets | `/etc/baldosa/secrets/<app>.toml`, `root:<app>` | `/etc/baldosa/secrets.toml`, `root:baldosa`, made from the old files (they stay until §5) |
| Ports, Caddy, `/srv/www`, the database, roles, schemas | — | unchanged |

Downtime: the seconds between the old units stopping and the new one answering (every app at once).

## 0. Before

- The commit with ADR-0040 is on `main`, and `just ci` passes on it.
- A fresh backup: `systemctl start platform-backup` and `journalctl -u platform-backup` (if the nightly
  run already wrote today's object, the bucket lock refuses a second one: take a local dump instead,
  `sudo -u postgres pg_dump -Fc baldosa > /var/backups/one-process/baldosa-before-adr-0040.dump`, directory
  mode 700). Nothing in this runbook touches the data; the dump is for an accident.
- On the VM, note which old units run: `platform status`. `[serve] apps` in
  `platform/config/production.toml` must list the same apps (it says identity, tiles, todos, cms, store,
  bus; add `messaging` there first if `baldosa@messaging` is enabled).

## 1. Release as usual

From the laptop, on a clean `main`:

```bash
just release
```

What it does on the VM with the new scripts, while the old units keep serving:

- `deploy.sh config` creates the OS user `baldosa`, writes `/etc/baldosa/secrets.toml` from the old
  `/etc/baldosa/secrets/<app>.toml` files (refusing a key found in two of them), writes the peer map and
  puts it on the socket's peer rule (`platform/postgres/peer-map.sh`: checked with PostgreSQL's own
  views, then a reload, never a restart), installs `baldosa.service` and `production.toml`;
- `deploy.sh release baldosa` unpacks the binary, checks the configuration of the served apps with it,
  and points `current` at it, but **restarts nothing**: it sees the old units and says
  "installing only; `deploy.sh one-process` switches over";
- the web releases, `run store catalogue apply` (already as `baldosa`, through the map) and the smoke test
  (answered by the old units) run as usual.

Check on the VM:

```bash
ls -l /etc/baldosa/secrets.toml                        # -rw-r----- root baldosa
grep -c '^[a-z]' /etc/baldosa/secrets.toml             # the sum of the old files' keys
cat /etc/baldosa/secrets/*.toml | grep -c '^[a-z]'
cat /etc/postgresql/17/main/pg_ident.conf              # map baldosa: baldosa → identity … bus
grep 'map=baldosa' /etc/postgresql/17/main/pg_hba.conf
```

## 2. Switch over

```bash
platform one-process
```

It checks that `baldosa` can log in as each served app's role (`SELECT current_user` over the socket),
writes the list of old units that are enabled or running to `/etc/baldosa/one-process-legacy-units`,
stops and disables them (`systemctl disable --now baldosa@<app>`), then enables and starts
`baldosa.service` and checks each served app's health through the gateway. If an app is not healthy it
shows the unit's last log lines, puts the old units back (§4) and fails.

## 3. Check

```bash
platform status                       # baldosa.service active; every baldosa@* inactive and disabled
platform smoke
journalctl -u baldosa -b | grep -E 'running|warm-up'      # "running" with every app
ps -o user= -C baldosa                # baldosa
sudo -u postgres psql baldosa -Atc "SELECT usename, count(*) FROM pg_stat_activity WHERE datname = 'baldosa' GROUP BY 1"
```

The last one lists each app's role, not `baldosa`. Then in a browser: sign in at `https://ehsandar.dev/tiles/`,
open a tile, the admin site's Bus section, Finexito, the store.

## 4. Rollback

Within the switch window (no secret changed in `secrets.toml` since):

```bash
platform one-process-rollback
```

It stops and disables `baldosa.service` and enables and starts the old units listed in
`/etc/baldosa/one-process-legacy-units`, then checks their health. They still work because their unit
file (`/etc/systemd/system/baldosa@.service` and its drop-ins), their users and their secrets files are
untouched, the map keeps every OS user logging in as its own role, and the new binary still runs one app
per process (`baldosa serve <app>` names the app, whatever `[serve] apps` says).

If the scripts themselves are at fault, the same by hand:

```bash
systemctl disable --now baldosa.service
for a in $(cat /etc/baldosa/one-process-legacy-units); do systemctl enable --now "baldosa@$a"; done
```

To go back in Git as well, revert the ADR-0040 commits and `just release` again: the old `deploy.sh`
releases to the old units. The user `baldosa`, `secrets.toml` and the map can stay; they do no harm.

## 5. Afterwards (once the switch has held for a few days)

Not before: these are what the rollback needs.

```bash
rm /etc/systemd/system/baldosa@.service
rm -r /etc/systemd/system/baldosa@*.service.d
systemctl daemon-reload
rm -r /etc/baldosa/secrets /etc/baldosa/one-process-legacy-units
for u in identity tiles todos cms store messaging bus; do id "$u" >/dev/null 2>&1 && userdel "$u"; done
```

`userdel` refuses a user that still has a process. `/root/platform-db-credentials` is unchanged (the
roles keep their names). Then note the date in [docs/decision-log.md](../../../docs/decision-log.md).
