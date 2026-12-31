# Infrastructure

**Summary.** One Hetzner Cloud VM serves everything on `baldosa.app`
([ADR-0019](../../docs/adr/0019-native-processes-one-caddy-monorepo.md)). Cloudflare is the only way in: the
Cloudflare Tunnel carries every hostname to **one native Caddy** on `127.0.0.1:8000`, which routes each path
to **a process on loopback or a static directory** ([ADR-0017](../../docs/adr/0017-single-origin-path-routing.md)). The
Rust apps (identity, tiles, todos, cms, store, messaging, mosaic, stats, scribe, bus) are **one binary, `baldosa`**
([ADR-0033](../../docs/adr/0033-one-binary.md)), run as **one process**, the systemd unit `baldosa.service`
([ADR-0040](../../docs/adr/0040-one-process-in-production.md)), not containers; web builds are
directories Caddy serves itself; **only Python would run in containers**, and today nothing does. PostgreSQL 17 runs on
the host, one database (`baldosa`) with a schema per app and the shared bus ([ADR-0018](../../docs/adr/0018-shared-host-postgresql.md),
[ADR-0034](../../docs/adr/0034-one-database-schema-per-app.md)). Images and backups live in
R2. The deploy workflow builds binaries and web builds, copies them to the VM as releases and switches a
`current` symlink. Everything that configures the VM is in [`platform/`](..).

---

## 1. Hostnames and paths

| Hostname / path | Goes to | Purpose |
|---|---|---|
| `baldosa.app/auth/*` | `identity` on `127.0.0.1:8081` | Platform sign-in ([Identity](../../identity/docs/identity.md)) |
| `baldosa.app/tiles/api/*` | `forward_auth` → `identity` `:8082/verify`, then `tiles` on `127.0.0.1:8080`, prefix stripped | Baldosa API (HTTP and WebSocket) |
| `baldosa.app/tiles/*` | static `/srv/www/tiles/current` (SPA: unknown paths such as `/tiles/@12,-4` serve `index.html`; `/tiles/assets/*` immutable for a year, the shell `no-cache`) | Baldosa web app |
| `baldosa.app/store/api/webhooks/stripe` | `store` on `127.0.0.1:8085` as `/webhooks/stripe`, **no `forward_auth`** (the store checks Stripe's signature) | Stripe's webhook ([Store](../../store/docs/store.md)) |
| `baldosa.app/store/api/*` | `forward_auth` → `identity` `:8082/verify`, then `store` on `127.0.0.1:8085`, prefix stripped | Store and wallet API |
| `baldosa.app/store/*` | static `/srv/www/store/current` (SPA, like Baldosa's; `/store/checkout/dev/{order}` is a screen route like any other) | Store web app |
| `baldosa.app/<app>/api/v1/ui/screens/inbox[/*]`, `…/ui/actions/inbox.*`, `…/v1/inbox/*` (Baldosa, Tasks, the store) | `forward_auth` with the app's id, then `messaging` on `127.0.0.1:8088` as `/v1/mounts/<app>/…` (`messaging_inbox`) | Each app's inbox and its bell ([Messaging §8](../../messaging/docs/messaging.md#8-the-inbox)) |
| `baldosa.app/messaging/api/*` | `forward_auth` → `identity` `:8082/verify`, then `messaging` on `127.0.0.1:8088`, prefix stripped | Messaging's admin section |
| `baldosa.app/bus/api/*` | `forward_auth` → `identity` `:8082/verify`, then `bus` on `127.0.0.1:8091`, prefix stripped | The admin site's Bus section ([Bus §4](../../bus/docs/bus.md#4-seeing-what-happens)) |
| `baldosa.app/mosaic/api/*` | `forward_auth` → `identity` `:8082/verify`, then `mosaic` on `127.0.0.1:8092`, prefix stripped; devices send `X-Mosaic-Device` instead of an access token | mosaic's API ([Pairing](../../mosaic/docs/pairing.md)) |
| `baldosa.app/stats/api/*` | `forward_auth` → `identity` `:8082/verify`, then `stats` on `127.0.0.1:8093`, prefix stripped | Events from the web apps, signed in or not; the admin section ([Stats](../../stats/docs/stats.md)). Baldosa's `/tiles/api/v1/ui/screens/stats/*` goes there too |
| `baldosa.app/scribe/api/*`, `/scribe/*` | `forward_auth` → `identity` `:8082/verify`, then `scribe` on `127.0.0.1:8094`, prefix stripped; the web app from `/srv/www/scribe` | What a device hears, as text, and as sound if somebody records it ([Scribe](../../scribe/docs/scribe.md)) |
| `baldosa.app/mosaic/*` | static `/srv/www/mosaic/current` (SPA) | mosaic's website |
| `baldosa.app/messaging/hooks/*`, `baldosa.app/messaging/u/*` | `messaging` on `127.0.0.1:8088` as `/hooks/…`, `/u/…`, **no `forward_auth`** (`messaging_public`: the provider's signature, or the link's token, is the check) | Resend's webhooks; unsubscribe links |
| `baldosa.app/` | redirect (302) to `/tiles/` | The front door is the wall |
| `baldosa.app/*` (anything else) | static `/srv/www/landing/current` | The page with every app, `/apps/`, and the site's icons and fonts ([`landing/`](../../landing)) |
| `www.baldosa.app` | `308` to `baldosa.app` | |
| `cdn.baldosa.app` | R2 bucket `baldosa-public` custom domain | All public reads, a folder per app ([ADR-0039](../../docs/adr/0039-platform-buckets-with-a-folder-per-app.md)): `tiles/` (`world.json`, chunks, tile documents, images), `cms/` (pictures), `mosaic/` (the device's apps) |
| `vpn.ehsandar.dev` | VM public IP, **DNS only** (not proxied) | Owner's personal WireGuard VPN, UDP 51820; see [`platform/vpn/`](../vpn/README.md) and [ADR-0014](../../docs/adr/0014-wireguard-vpn-on-the-vm.md) |

DNS: every web hostname is a proxied CNAME to the tunnel (`<tunnel id>.cfargotunnel.com`; `cloudflared
tunnel route dns -f hetzner <host>` once an A record of the same name is deleted). TLS ends at Cloudflare;
the tunnel's ingress ([`platform/cloudflared/config.yml`](../cloudflared/config.yml)) sends every
hostname to `http://127.0.0.1:8000`, and the gateway ([`platform/caddy/Caddyfile`](../caddy/Caddyfile))
picks the route by host and path.

## 2. Topology

```mermaid
flowchart TB
    subgraph gh[GitHub]
        repo[repo] --> ci[Actions: checks, binaries, web build]
    end

    subgraph cfz[Cloudflare]
        dns[DNS + TLS + WAF + cache]
        r2i[(R2 baldosa-public)]
        r2p[(R2 baldosa-private)]
        r2b[(R2 baldosa-backups)]
    end

    subgraph vm[Hetzner VM · Ubuntu 26.04]
        cfd[cloudflared<br/>systemd]
        gw[Caddy :8000<br/>systemd]
        subgraph one[baldosa.service · one process, OS user baldosa]
            idp[identity :8081/:8082]
            api[tiles :8080]
            fx[todos :8083]
            cms[cms :8084]
            st[store :8085 / :8086 internal]
        end
        www[/srv/www/tiles · todos · cms · store · landing/]
        bk[platform-backup.timer]
        pg[(PostgreSQL 17<br/>baldosa: identity · tiles · todos · cms · store · messaging · bus)]
    end

    ci -- ssh: bundle → platform/deploy.sh --> vm
    dns <--> cfd
    cfd --> gw
    gw --> idp
    gw --> api
    gw --> fx
    gw --> st
    st -- :8090 internal --> api
    api -- :8086 internal --> st
    gw --> www
    one -- socket, peer map: each app as its own role --> pg
    bk -- socket, peer --> pg
    api --> r2i
    api --> r2p
    bk --> r2b
```

## 3. Hetzner VM

| Item | Choice |
|---|---|
| Type | CX22-class (2 vCPU, 4 GB RAM, 40 GB disk) |
| OS | Ubuntu 26.04 LTS, unattended security upgrades |
| Access | SSH key only; CI deploys as `root` (a narrower `deploy` user is a follow-up) |
| Firewall | ufw: inbound **22/tcp** and **51820/udp** (WireGuard) only; 5432 open only to a container bridge (unused today) and the VPN. No HTTP port: the tunnel dials out. The Hetzner Cloud Firewall, if one is attached, should allow the same and nothing more |
| Set-up | [`platform/setup.sh`](../setup.sh) (idempotent): Caddy and cloudflared from their apt repositories, rclone, PostgreSQL ([`platform/postgres/setup-host.sh`](../postgres/setup-host.sh)), the service user `baldosa`, directories, secret files from templates, ufw, then `deploy.sh config` |
| PostgreSQL | 17 from PGDG: one database `baldosa` (and `baldosa_staging`), a schema per app owned by the app's role, `bus` owned by `bus` ([`platform-db.sh`](../postgres/platform-db.sh)). Native services connect over `/var/run/postgresql` with **`peer`** authentication, no password: the backup as OS user and role `backup`, and `baldosa.service` as OS user `baldosa`, which the peer map `baldosa` ([`peer-map.sh`](../postgres/peer-map.sh), `pg_ident.conf`) lets log in as each app's own role and nothing else; containers (none today) and the VPN use TCP with a password (`/root/platform-db-credentials`); CONNECT only for the app roles; no role has rights on another app's schema |
| VPN | WireGuard `wg0` + VPN-only `unbound`, [`platform/vpn/setup.sh`](../vpn/README.md); from the VPN, `psql -h 10.77.77.1` reaches the databases |
| Backups | Hetzner snapshots weekly + nightly dumps of every database to R2 |

## 4. What runs

| Unit / container | What | Notes |
|---|---|---|
| `caddy.service` | Gateway (apt package, `/etc/caddy/Caddyfile` + `snippets.caddy`) | `127.0.0.1:8000`; admin API on `localhost:2019` for `systemctl reload caddy`. Strips client `X-Auth-*` headers (including `X-Auth-Roles`); sends `/<app>/api/v1/ui/screens/pages/*` to the CMS (`cms_pages`), and `/<app>/api/v1/ui/screens/content/*`, `/<app>/api/v1/ui/actions/content.*` and `/<app>/api/v1/media/*` too (`cms_content`, ADR-0029); sets `CF-Connecting-IP` to the resolved client |
| `cloudflared.service` | Tunnel `hetzner` ([unit](../systemd/cloudflared.service)) | Locally managed ingress `/etc/cloudflared/config.yml`; `TUNNEL_TOKEN` in `/etc/cloudflared/env`; metrics on `127.0.0.1:20241` |
| `baldosa.service` | `baldosa serve` ([unit](../systemd/baldosa.service)): every app in `[serve] apps` of `production.toml`, each with its listeners and its bus work | User `baldosa`; each app logs in to PostgreSQL as its own role through the peer map; one app failing stops the process and systemd restarts it with every app; `MemoryHigh=1G`, `MemoryMax=1536M`. The apps, in start order: |
| ↳ identity | | Role `identity`; `127.0.0.1:8081` public, `:8082` internal; health `/auth/readyz` |
| ↳ tiles | | Role `tiles`; `127.0.0.1:8080`, `:8090` internal (the store's signed grant-type and describe calls, never routed); health `/readyz`; migrations (its own and the bus's) at start-up, then the one-off start-up tasks (`warmup.rs`); publisher and the bus (sweepers, ad projection, tile pictures) in-process; `tiles.cms.secret` pairs it with the CMS |
| ↳ todos | | Role `todos`; `127.0.0.1:8083`, no internal listener (the CMS's events come on the bus); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (task descriptions to and from the CMS); `todos.cms.secret` pairs it with the CMS ([Tasks](../../todos/docs/todos.md)) |
| ↳ cms | | Role `cms`; `127.0.0.1:8084`, `:8087` internal (the apps' signed document calls, never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (picture processing; its `cms.document.*` events); answers every app's `/pages/` and `/content/` mounts and picture uploads; secrets: storage (Baldosa's buckets, prefix `cms/`) and one shared secret per app ([CMS](../../cms/docs/cms.md), [Templates and documents](../../cms/docs/content-templates.md)) |
| ↳ store | | Role `store`; `127.0.0.1:8085` public, `:8086` internal (the apps' wallet calls, never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus (payments, grants for apps, schedules) in-process; calls Stripe ([Store](../../store/docs/store.md)) |
| ↳ messaging | | Role `messaging`; `127.0.0.1:8088` public, `:8089` internal (a health check only: identity's and the CMS's events and the apps' message requests come on the bus; never routed); health `/healthz`; migrations (its own and the bus's) at start-up; the bus in-process (requests, planning, sending through Resend, provider events, campaigns); reads people from identity's internal API (`messaging.identity.service_secret`); not in `[serve] apps` until its first deploy ([platform runbook §7](runbooks/platform.md#7-one-off-messagings-first-deploy-email-through-resend)) ([Messaging](../../messaging/docs/messaging.md)) |
| ↳ mosaic | | Role `mosaic`; `127.0.0.1:8092`, no internal listener; health `/healthz`; its migrations at start-up; writes the device's apps and firmware to R2 `baldosa-public` under `mosaic/`; opens device sessions at identity's internal API (`mosaic.identity.service_secret`) ([Pairing](../../mosaic/docs/pairing.md)) |
| ↳ stats | | Role `stats`; `127.0.0.1:8093`, no internal listener; health `/healthz`; its migrations at start-up ([Stats](../../stats/docs/stats.md)) |
| ↳ scribe | | Role `scribe`; `127.0.0.1:8094`, no internal listener; health `/healthz`; its speech models in `[scribe.models] dir` ([Scribe](../../scribe/docs/scribe.md)). |
| ↳ bus | | Role `bus` (owner of schema `bus`); `127.0.0.1:8091`; health `/healthz`; the bus's migrations at start-up; the admin site's one Bus section for every app, and the bus's upkeep (expired leases, pruning), run here only ([Bus](../../bus/docs/bus.md)) |
| `platform-backup.timer` → `.service` | [`platform/backup/`](../backup) scripts, 03:00 UTC daily | OS user `backup` (peer → role `backup`, `pg_read_all_data`); `pg_dump -Fc` of each database in `BACKUP_DATABASES` (`baldosa`; one app: `pg_restore -n <app>`) → `baldosa-backups/pg/<db>/YYYY/MM/DD.dump`; keeps 30 daily + 12 monthly |
| `postgresql@17-main` | The database server; database `baldosa`, schemas `identity`, `tiles`, `todos`, `cms`, `store`, `messaging`, `mosaic`, `stats`, `scribe`, `bus` | see §3 |

[`baldosa.service`](../systemd/baldosa.service) runs `ExecStart=/opt/baldosa/current/baldosa serve` as
`User=baldosa`, with `BALDOSA_CONFIG=/etc/baldosa/production.toml:/etc/baldosa/secrets.toml`; which apps
it runs is `[serve] apps` in [`production.toml`](../config/production.toml), so adding or dropping an app
is configuration, not a unit ([ADR-0040](../../docs/adr/0040-one-process-in-production.md)). Each app keeps
its own loopback ports, so Caddy routes as before. Native units run hardened: their own user,
`ProtectSystem=strict`, `PrivateTmp`, `NoNewPrivileges`, no capabilities, `@system-service` syscall
filter, `MemoryDenyWriteExecute`, a `MemoryMax`. Logs go to the journal (`journalctl -u baldosa`; each
line carries its app, `app=tiles`). Docker is installed but disabled: no containers run.

**Releases.** The binary lives in `/opt/baldosa/releases/<sha>/tiles`, web builds in
`/srv/www/<app>/releases/<sha>/`; `current` is a symlink. `platform/deploy.sh release baldosa` unpacks, checks
the configuration of every app it will serve with the new binary (`baldosa check`, which reads
`[serve] apps`), switches the symlink, restarts `baldosa.service`, checks each served app's health through
the gateway, and switches back (restarting again) if a check fails; the newest five releases are kept. On the VM the script is also the command
`platform` (`platform status`, `platform rollback baldosa`, `platform run tiles admin world`,
`platform smoke`).

## 5. Configuration and secrets

Every app reads one configuration tree ([Apps §4](../../kit/docs/app-template.md)): its compiled-in defaults
(`<app>/config/default.toml`), then the files in `BALDOSA_CONFIG` in order, then `BALDOSA_<APP>__…`
environment variables. In production the one process reads two files:

| Where | Holds | Template |
|---|---|---|
| `/etc/baldosa/production.toml` (644) | `environment = "production"`, JSON logs, and per app what differs from its defaults: binds, public origin, client IP header, Cloudflare trust, CORS origin, web and CDN URLs, internal URLs, the database URL (socket, peer), identity's sign-in methods, the store's payment provider, messaging's email connector. No secrets | [`platform/config/production.toml`](../config/production.toml), installed by `deploy.sh config` |
| `/etc/baldosa/secrets.toml` (640, `root:baldosa`) | Every app's secrets, as flat dotted keys that start with the app's name (`tiles.storage.secret_access_key = "…"`): Google client, signing key, R2 keys, Stripe keys, and the secrets shared between two apps (under both apps' keys, same value; `platform messaging-link` fills in messaging's, every `deploy.sh config` the CMS's with identity) | [`platform/config/secrets.example.toml`](../config/secrets.example.toml); `deploy.sh config` creates it (from the old `/etc/baldosa/secrets/<app>.toml` files, if any) |
| `/etc/cloudflared/env` | `TUNNEL_TOKEN` | [`cloudflared.env.example`](../env/cloudflared.env.example) |
| `/etc/platform/backup.env` | `BACKUP_DATABASES`, R2 backup endpoint, keys, bucket, retention | [`backup.env.example`](../env/backup.env.example) |
| GitHub `production` environment | `SSH_HOST`, `SSH_USER`, `SSH_DEPLOY_KEY`, `SSH_KNOWN_HOSTS`; variable `PLATFORM_URL` | — |

The process holds every app's secrets; each app reads only its own section, and the OS no longer
separates them (ADR-0040). `dev_auth` must never be on in production: with the environment
`production` every app refuses to start when it is, and on other unsafe settings (development keys and
secrets, `http` URLs).

The buckets — names, public domain, CORS, lifecycle and lock rules — are described in
[`platform/r2/buckets.json`](../r2/buckets.json) and applied with `just r2-apply`
(wrangler); change the file, never the dashboard. CORS allows `https://baldosa.app` (and the local origins).
R2 API tokens are scoped per bucket with the least privilege. The backup bucket has a **bucket lock** on
`pg/` for slightly less than the daily window, so a leaked token or a pruning bug cannot destroy recent
dumps — which also means a second backup on the same day cannot overwrite that day's object.

## 6. CI/CD

```mermaid
flowchart LR
    trig[just release, on the laptop] --> dchk[just ci<br/>fmt · clippy · sqlx caches · tests · contracts<br/>tsc · lint · tests · web builds]
    dchk --> bin[cross-compile baldosa<br/>cargo zigbuild, x86_64 Linux, glibc 2.39]
    bin --> web[build tiles-web · todos-web · cms-web · store-web · admin-web]
    web --> dep[bundle: platform/ landing/ + tarballs<br/>scp → /opt/platform/src]
    dep --> cfg[deploy.sh config<br/>gateway · tunnel · units]
    cfg --> rel[deploy.sh release baldosa<br/>then each web build and landing]
    rel --> smoke[smoke through the gateway<br/>+ public check]
```

- **A `v*` tag releases** on GitHub Actions ([ADR-0052](../../docs/adr/0052-releases-on-github-from-a-tag.md), [`deploy.yml`](../../.github/workflows/deploy.yml)): all
  checks, the builds, then [`ship.sh`](../ship.sh), which runs `deploy.sh` on the VM. The release id is the commit's sha. Pushes to
  branches run nothing; `just ci` runs the checks locally.
- **The fallback is the laptop** ([`platform/release.sh`](../release.sh), `just release`): `just ci`, the same builds, the same `ship.sh`.
- **The binary** (every app compiled in) is built on Ubuntu 24.04, or cross-compiled on the laptop with `cargo zigbuild` for
  `x86_64-unknown-linux-gnu`, linked against glibc 2.39, so it runs on the VM's Ubuntu (2.43) and anything
  from 24.04 on. TLS is rustls; C code (aws-lc, ring) is compiled by zig.
- **Config** (`deploy.sh config`): the Caddyfile is validated before it replaces the old one and Caddy only
  reloads when it changed; cloudflared and `baldosa.service` restart only when their unit or configuration
changed. It also keeps the peer map in step (`peer-map.sh`, a reload only when it changed).
  The deploy workflow runs it with `--releases-follow`: changed units are only reloaded, and the apps restart
  with the new binary in the release step, so a setting only the new binary knows never reaches the old one
  (that took the store down on 2026-12-12).
- **Web** is built with `VITE_API_BASE_URL=/tiles/api` (same origin) and Vite `base: '/tiles/'`.
- **Without Actions**: `just deploy-config` pushes `platform/` and `landing/` from a clean
  checkout and applies them, without a new binary.
- **Rollback**: `just rollback <app>` (or `platform rollback <app>` on the VM; `baldosa` is the binary,
  every app at once) — see the
  [Deploy runbook](runbooks/deploy.md).

## 7. Observability

| Need | v1 approach |
|---|---|
| Logs | `tracing` JSON to the journal (`journalctl -u baldosa`; one app: `journalctl -u baldosa -o cat \| grep '"app":"tiles"'`) |
| Uptime | Free external check (e.g. UptimeRobot / Better Stack) on `/tiles/api/readyz`, alerts by email |
| Backups | `systemctl list-timers platform-backup.timer`, `journalctl -u platform-backup`; alerting on failure is a follow-up |
| Errors | Optional: Sentry free tier for both server and app |
| Metrics | Later: Prometheus endpoint `/metrics` if needed |

## 8. Cost estimate

| Item | Monthly |
|---|---|
| Hetzner CX22-class VM | ≈ €4–5 |
| Hetzner snapshots | < €1 |
| Cloudflare DNS, TLS, Tunnel, CDN cache | €0 |
| R2 (≤ 10 GB, no egress fees) | €0 |
| Domain | already owned |
| **Total** | **≈ €5–6** |
