# Runbook · Platform

The platform is what every app on `ehsandar.dev` shares: the Caddy gateway, the identity service, the
Cloudflare tunnel, PostgreSQL on the host and the backups ([ADR-0016](../adr/0016-platform-identity-service-and-gateway.md),
[ADR-0017](../adr/0017-single-origin-path-routing.md), [ADR-0018](../adr/0018-shared-host-postgresql.md),
[Identity & gateway](../16-identity.md)).

| Where | What |
|---|---|
| `/opt/platform` | `docker-compose.yml`, `Caddyfile`, `cloudflared/config.yml`, `.env` (mode 600) |
| `/opt/baldosa` | Baldosa's `docker-compose.yml` and `.env` |
| host PostgreSQL 17 | databases `identity`, `baldosa`, `finexito` and their `_staging` copies; `/root/platform-db-credentials` |

## 1. Moving the VM to the platform (once)

There are no real users yet, so nothing is migrated: the old Baldosa database container is retired and every
database starts empty. **[human]** steps need your accounts.

1. **[human] Google Cloud** → the web OAuth client → *Authorised redirect URIs*: add
   `https://ehsandar.dev/auth/google/callback`. Note the client id and secret.
2. On the VM, from an up-to-date checkout (the branch with the platform; `just deploy-vm` leaves one in
   `/opt/baldosa/src`), find Finexito's app container (`docker ps`) and run:
   ```bash
   sudo GOOGLE_CLIENT_ID=… GOOGLE_CLIENT_SECRET=… infra/platform/bootstrap.sh --finexito-container <name> --finexito-port 3000
   ```
   It installs and configures PostgreSQL, writes both `.env` files (moving the old one to
   `/opt/baldosa/.env.pre-platform`), stops the old `postgres`, `cloudflared` and `backup` containers, builds
   the images, starts both stacks and checks `/auth/readyz`, `/baldosa/api/readyz` and `/baldosa/` from inside
   the `platform` network. Re-running it is safe.
3. **[human] Cloudflare DNS**: replace the apex `A`/`AAAA` records of `ehsandar.dev` with a proxied `CNAME` to
   `eb1763a1-303d-42ad-aa6e-e321810a5d33.cfargotunnel.com` (or `cloudflared tunnel route dns -f baldosa-hetzner ehsandar.dev`).
   The old `baldosa` and `baldosa-api` records already point at the tunnel.
4. Check from anywhere: `https://ehsandar.dev/` (Finexito), `https://ehsandar.dev/baldosa/` (sign in with
   Google), `https://baldosa.ehsandar.dev/` (redirects).
5. Retire Finexito's own Caddy (ports 80/443 are no longer used) and point Finexito at
   `postgres://finexito:…@172.30.0.1:5432/finexito`; remove its database container when it is happy.
6. **[human] R2**: `just r2-apply` so the buckets' CORS allows `https://ehsandar.dev` (image uploads).
7. Later, when nothing needs them: `docker volume rm baldosa-production_pgdata baldosa-production_backups`.

## 2. Day to day

| Task | Command (on the VM) |
|---|---|
| Logs | `cd /opt/platform && docker compose logs -f caddy identity` |
| Suspend / restore a person everywhere | `cd /opt/platform && docker compose run --rm identity suspend someone@example.com` (`restore`) |
| Who signed in | `sudo -u postgres psql identity -c "SELECT at, app_id, provider, outcome, ip FROM sign_in_events ORDER BY at DESC LIMIT 50"` |
| A database shell | `sudo -u postgres psql baldosa` (or, from the VPN, `psql -h 10.77.77.1 -U baldosa baldosa`) |
| Backups now | `cd /opt/platform && docker compose run --rm backup backup` |
| Restore one database | Stop the app; `docker compose run --rm -v /tmp:/restore backup fetch pg/baldosa/YYYY/MM/DD.dump /restore/baldosa.dump`; then `sudo -u postgres dropdb --force baldosa && sudo -u postgres createdb --owner=baldosa baldosa && sudo -u postgres pg_restore --no-owner --role=baldosa -d baldosa /tmp/baldosa.dump`; start the app ([backup & restore](backup-restore.md)) |

## 3. Adding an app

See [Identity §11](../16-identity.md#11-adding-an-app): register it in the identity config, give it a database
(`sudo infra/postgres/setup-host.sh --databases "<id>"`), put its containers on the `platform` network, add its
routes to `infra/platform/Caddyfile` and deploy.

## 4. Rotating secrets

| Secret | How |
|---|---|
| Signing key | [Identity §7](../16-identity.md#7-signing-keys) |
| Service secret of an app | New `openssl rand -hex 32` in both `.env` files (`BALDOSA_SERVICE_SECRET`, `BALDOSA_AUTH__SERVICE_SECRET`), restart identity and the app |
| Google client secret | Google Cloud console → new secret → `/opt/platform/.env` → `docker compose up -d identity` |
| Database password | `sudo infra/postgres/setup-host.sh --rotate <role>` |
