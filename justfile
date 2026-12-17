# Task runner for the whole repository (Baldosa, Finexito, the CMS, the store, identity, the platform, the landing page). `just` lists recipes; see docs/10-development.md and docs/runbooks/local-development.md.

set dotenv-load := true
set shell := ["bash", "-euo", "pipefail", "-c"]

# Development databases (ADR-0032): `<app>_dev` on the VM's PostgreSQL, reached over the WireGuard VPN at
# db.vpn.internal (10.77.77.1) from every machine, the VM included. DEV_PG_HOST points them at another Postgres that has the
# same roles (e.g. a local one: platform/postgres/dev-dbs.sh). Never a production or staging database.
pg := env("DEV_PG_HOST", "db.vpn.internal") + ":5432"
export DATABASE_URL := env("DATABASE_URL", "postgres://baldosa_dev:baldosa_dev@" + pg + "/baldosa_dev")

compose := "docker compose -f baldosa/infra/docker-compose.dev.yml"
web_pkg := "baldosa/clients/web/package.json"

# List recipes.
default:
    @just --list

# Identity service, Finexito, CMS, store and messaging dev databases (their migrations run when they start).
identity_db := "postgres://identity_dev:identity_dev@" + pg + "/identity_dev"
finexito_db := "postgres://finexito_dev:finexito_dev@" + pg + "/finexito_dev"
cms_db := "postgres://cms_dev:cms_dev@" + pg + "/cms_dev"
store_db := "postgres://store_dev:store_dev@" + pg + "/store_dev"
messaging_db := "postgres://messaging_dev:messaging_dev@" + pg + "/messaging_dev"
# Messaging's service secret for identity's internal API in development (identity's default is empty: production
# refuses development secrets).
messaging_identity_secret := env("IDENTITY_APPS__MESSAGING__SERVICE_SECRET", "dev-messaging-service-secret")
# The bus crate's own database: its offline query cache is prepared against it, its tests start from it.
bus_db := "postgres://bus_dev:bus_dev@" + pg + "/bus_dev"

# Run everything locally behind the gateway on http://localhost:8000/baldosa/, /finexito/, /c/, /store/ and /admin/: infra, migrations, the
# identity service (:8081/:8082, dev sign-in on), the API on :8080, messaging (:8088/:8089, the apps' inboxes) and
# the web client on :5173.
# BALDOSA_DEV_AUTH=1 (dev tools in the API) unless the environment already sets it.
dev: db-check infra-up migrate
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    (cd identity && DATABASE_URL="{{ identity_db }}" IDENTITY_DEV_AUTH="${IDENTITY_DEV_AUTH:-true}" IDENTITY_APPS__MESSAGING__SERVICE_SECRET="{{ messaging_identity_secret }}" cargo run -- serve) &
    (cd baldosa/server && BALDOSA_DEV_AUTH="${BALDOSA_DEV_AUTH:-1}" cargo run --bin baldosa -- serve) &
    (cd finexito/server && DATABASE_URL="{{ finexito_db }}" cargo run -- serve) &
    (cd cms/server && DATABASE_URL="{{ cms_db }}" cargo run -- serve) &
    (cd store/server && DATABASE_URL="{{ store_db }}" cargo run -- serve) &
    (cd messaging/server && DATABASE_URL="{{ messaging_db }}" cargo run -- serve) &
    pnpm -C finexito/web dev &
    pnpm -C cms/web dev &
    pnpm -C store/web dev &
    pnpm -C admin/web dev &
    if [ -f {{ web_pkg }} ]; then
        pnpm -C baldosa/clients/web dev &
    else
        echo "baldosa/clients/web not found: running the API only"
    fi
    wait

# Run only the API (http://localhost:8080), with the dev sign-in enabled unless BALDOSA_DEV_AUTH is set.
api:
    cd baldosa/server && BALDOSA_DEV_AUTH="${BALDOSA_DEV_AUTH:-1}" cargo run --bin baldosa -- serve

# Run only Finexito's server (:8083) and web app (:5174); through the gateway: http://localhost:8000/finexito/.
finexito:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    (cd finexito/server && DATABASE_URL="{{ finexito_db }}" cargo run -- serve) &
    pnpm -C finexito/web dev &
    wait

# Run only the CMS's server (:8084) and web app (:5175); through the gateway: http://localhost:8000/c/
# (and every app's /pages/…). Load the showcase content once with `just cms-seed`.
cms:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    (cd cms/server && DATABASE_URL="{{ cms_db }}" cargo run -- serve) &
    pnpm -C cms/web dev &
    wait

# Run only the store's server (:8085 public, :8086 internal) and web app (:5177); through the gateway:
# http://localhost:8000/store/. Load the demo catalogue once with `just store-seed`. Payments use the dev
# provider (docs/20-store.md §12); Baldosa (:8090 internal) must run for its grants to be delivered.
store:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    (cd store/server && DATABASE_URL="{{ store_db }}" cargo run -- serve) &
    pnpm -C store/web dev &
    wait

# Messaging has no web app: its admin is a section of the admin site (http://localhost:8000/admin/).
# Run only the messaging service (:8088 public, :8089 internal; docs/23-messaging.md).
messaging:
    cd messaging/server && DATABASE_URL="{{ messaging_db }}" cargo run -- serve

# Run only the admin site's shell (:5176); through the gateway: http://localhost:8000/admin/. It shows the
# section of every app that is running (`just dev` runs them all); grant yourself `admin` with `just grant`.
admin:
    pnpm -C admin/web dev

# Load the CMS's showcase content (cms/server/seed/) and publish it; `just cms-seed --overwrite` replaces it.
cms-seed *args:
    cd cms/server && DATABASE_URL="{{ cms_db }}" cargo run -q -- seed {{ args }}

# Load the store's demo catalogue (docs/20-store.md §13); arguments go to `store seed`.
store-seed *args:
    cd store/server && DATABASE_URL="{{ store_db }}" cargo run -q -- seed {{ args }}

# Grant a role (admin, platform.admin, cms.editor, baldosa.admin, finexito.admin, store.admin, member;
# identity/config/default.toml) to a local user.
grant email role:
    cd identity && DATABASE_URL="{{ identity_db }}" cargo run -q -- grant {{ email }} {{ role }}

# Run only the identity service (:8081 public, :8082 internal), with the dev sign-in.
identity:
    cd identity && DATABASE_URL="{{ identity_db }}" IDENTITY_DEV_AUTH="${IDENTITY_DEV_AUTH:-true}" IDENTITY_APPS__MESSAGING__SERVICE_SECRET="{{ messaging_identity_secret }}" cargo run -- serve

# Create or re-assert every `<app>_dev` role and database on the VM's PostgreSQL (ADR-0032; safe to repeat).
# Needs root SSH to the VM. Add a new app's name to platform/postgres/dev-dbs.sh first.
dev-dbs host="hetzner":
    ssh {{ host }} 'sudo bash -s' < platform/postgres/dev-dbs.sh
    ssh {{ host }} 'sudo bash -s' < platform/postgres/owner-role.sh

# Create (or with --rotate, re-key) the `owner` login: every database, full rights, VPN only (ADR-0032 §6).
# The password goes to /root/platform-db-credentials on the VM: `ssh hetzner grep owner: /root/platform-db-credentials`.
owner-role *args:
    ssh hetzner 'sudo bash -s -- {{ args }}' < platform/postgres/owner-role.sh

# Check that the dev databases answer (the VPN must be up, except on the VM itself).
db-check:
    @pg_isready -q -h "{{ replace(pg, ':5432', '') }}" -p 5432 -t 5 || { echo "dev Postgres at {{ pg }} does not answer: connect the WireGuard VPN (docs/10-development.md §5)"; exit 1; }

# Run only the web client (http://localhost:5173/baldosa/; through the gateway: http://localhost:8000/baldosa/).
web:
    @if [ -f {{ web_pkg }} ]; then pnpm -C baldosa/clients/web dev; else echo "baldosa/clients/web does not exist yet"; exit 1; fi

# The BUI gallery on http://localhost:5180: every conformance fixture rendered by @ehsandar/bui.
gallery:
    pnpm -C bui/web dev

# Start MinIO and the gateway (compose project `baldosa`) and create the buckets. Postgres is not local:
# the dev databases live on the VM (ADR-0032, `just db-check`).
infra-up:
    {{ compose }} up -d --wait minio gateway
    {{ compose }} run --rm minio-init

# Stop the local infrastructure (data volumes are kept).
infra-down:
    {{ compose }} down

# Apply pending migrations to every app's dev database (the `sqlx` macros check queries against them).
migrate:
    # Offline builds: the query cache must not depend on the migrations this recipe is about to apply.
    cd baldosa/server && SQLX_OFFLINE=true cargo run -q --bin baldosa -- migrate
    cd identity && SQLX_OFFLINE=true DATABASE_URL="{{ identity_db }}" cargo run -q -- migrate
    cd finexito/server && SQLX_OFFLINE=true DATABASE_URL="{{ finexito_db }}" cargo run -q -- migrate
    cd cms/server && SQLX_OFFLINE=true DATABASE_URL="{{ cms_db }}" cargo run -q -- migrate
    cd store/server && SQLX_OFFLINE=true DATABASE_URL="{{ store_db }}" cargo run -q -- migrate
    cd messaging/server && SQLX_OFFLINE=true DATABASE_URL="{{ messaging_db }}" cargo run -q -- migrate

# New sequential SQL migration: just migration-add create_rentals
migration-add name:
    cd baldosa/server && sqlx migrate add --sequential {{ name }}

# Drop, recreate and migrate Baldosa's dev database (baldosa_dev), then seed it.
db-reset:
    cd baldosa/server && sqlx database reset -y
    just seed

# Seed a demo world (64 × 64, ~300 listings) and publish it to MinIO; `just seed --reset` recreates it.
# Needs `just infra-up`. Flags: --width --height --members --listings --rng-seed (see docs/10-development.md §6).
seed *args:
    cd baldosa/server && cargo run -q --bin baldosa -- seed {{ args }}

# Regenerate the committed contracts (bui/contracts/, baldosa/contracts/) and the web client's types.
gen:
    cd bui/rust && cargo run -q --bin bui-contracts
    cd baldosa/server && cargo run -q --bin baldosa -- gen-contracts --out-dir ../contracts
    pnpm -C bui/web gen
    @if [ -f {{ web_pkg }} ]; then pnpm -C baldosa/clients/web gen; fi

# Fail if the committed contracts differ from what the server generates.
gen-check:
    cd bui/rust && cargo run -q --bin bui-contracts -- --check
    pnpm -C bui/web gen:check
    cd baldosa/server && cargo run -q --bin baldosa -- gen-contracts --check --out-dir ../contracts

# Refresh the sqlx offline query cache in baldosa/server/.sqlx (commit the result).
sqlx-prepare:
    cd baldosa/server && cargo sqlx prepare --workspace -- --all-targets

# Refresh the bus crate's offline query cache in bus/.sqlx (commit the result); rebuilds schema `bus` in
# its dev database (bus_dev) first.
bus-prepare:
    BUS_DATABASE_URL="{{ bus_db }}" bus/prepare.sh

# Formatting, lints, sqlx caches, contracts, and web typecheck + lint (part of `just ci`).
check:
    cd baldosa/server && cargo fmt --all --check
    cd baldosa/server && cargo clippy --all-targets -- -D warnings
    cd baldosa/server && cargo sqlx prepare --workspace --check -- --all-targets
    cd bui/rust && cargo fmt --check
    cd bui/rust && cargo clippy --all-targets -- -D warnings
    cd bui/server && cargo fmt --check
    cd bui/server && cargo clippy --all-targets --all-features -- -D warnings
    cd bus && cargo fmt --check
    cd media && cargo fmt --check
    cd media && cargo clippy --all-targets -- -D warnings
    cd bus && SQLX_OFFLINE=true cargo clippy --all-targets --all-features -- -D warnings
    BUS_DATABASE_URL="{{ bus_db }}" bus/prepare.sh --check
    pnpm -C bui/web typecheck && pnpm -C bui/web lint
    cd identity && cargo fmt --all --check
    cd identity && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    cd identity && DATABASE_URL="{{ identity_db }}" cargo sqlx prepare --check -- --all-targets
    cd finexito/server && cargo fmt --check
    cd finexito/server && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    cd finexito/server && DATABASE_URL="{{ finexito_db }}" cargo sqlx prepare --check -- --all-targets
    pnpm -C finexito/web typecheck && pnpm -C finexito/web lint
    cd cms/server && cargo fmt --check
    cd cms/server && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    cd cms/server && DATABASE_URL="{{ cms_db }}" cargo sqlx prepare --check -- --all-targets
    pnpm -C cms/web typecheck && pnpm -C cms/web lint
    cd store/server && cargo fmt --check
    cd store/server && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    cd store/server && DATABASE_URL="{{ store_db }}" cargo sqlx prepare --check -- --all-targets
    pnpm -C store/web typecheck && pnpm -C store/web lint
    cd messaging/server && cargo fmt --check
    cd messaging/server && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    cd messaging/server && DATABASE_URL="{{ messaging_db }}" cargo sqlx prepare --check -- --all-targets
    cd messaging/client && cargo fmt --check
    cd messaging/client && SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings
    pnpm -C admin/web typecheck && pnpm -C admin/web lint
    just gen-check
    @if [ -f {{ web_pkg }} ]; then pnpm -C baldosa/clients/web typecheck && pnpm -C baldosa/clients/web lint; else echo "baldosa/clients/web not found: skipping web checks"; fi

# All tests: Rust (unit + integration against the dev databases; `sqlx::test` makes a throwaway database per
# test) and, if present, web.
test:
    cd baldosa/server && cargo test
    cd bui/rust && cargo test
    cd bui/server && cargo test --all-features
    cd media && cargo test
    cd bus && DATABASE_URL="{{ bus_db }}" cargo test --all-features
    pnpm -C bui/web test
    cd identity && DATABASE_URL="{{ identity_db }}" cargo test
    cd finexito/server && DATABASE_URL="{{ finexito_db }}" cargo test
    cd cms/server && DATABASE_URL="{{ cms_db }}" cargo test
    cd store/server && DATABASE_URL="{{ store_db }}" cargo test
    cd messaging/server && DATABASE_URL="{{ messaging_db }}" cargo test
    cd messaging/client && cargo test
    @if [ -f {{ web_pkg }} ]; then pnpm -C baldosa/clients/web test; else echo "baldosa/clients/web not found: skipping web tests"; fi

# Format Rust code.
fmt:
    cd baldosa/server && cargo fmt --all
    cd bui/rust && cargo fmt
    cd bui/server && cargo fmt
    cd bus && cargo fmt
    cd media && cargo fmt
    cd finexito/server && cargo fmt
    cd cms/server && cargo fmt
    cd store/server && cargo fmt
    cd messaging/server && cargo fmt
    cd messaging/client && cargo fmt

# Production builds of every web app (what deploy.yml ships); catches build-only errors.
build-web:
    pnpm -C bui/web build
    pnpm -C baldosa/clients/web build
    pnpm -C finexito/web build
    pnpm -C cms/web build
    pnpm -C store/web build
    pnpm -C admin/web build

# Needs the dev databases (`just db-check`) and MinIO (`just infra-up`); MinIO tests fail instead of
# skipping, as in CI. Pushes run no CI, so run this before pushing and before `just release`.
# Everything the GitHub check workflows run, locally.
ci: db-check infra-up
    just check
    REQUIRE_MINIO_TESTS=1 just test
    just build-web

# --- Production (docs/09-infrastructure.md, docs/runbooks/deploy.md) ---------------------------------

# `just r2-apply --dry-run` prints the wrangler commands instead of running them.
# Create / re-assert the Cloudflare R2 buckets described in baldosa/infra/r2/buckets.json (needs `wrangler login`).
r2-apply *args:
    baldosa/infra/r2/apply.sh {{ args }}

# Validate the gateway configuration (production and local) with Caddy in Docker.
caddy-check:
    #!/usr/bin/env bash
    set -euo pipefail
    for f in Caddyfile Caddyfile.dev; do
        docker run --rm -v "$PWD/platform/caddy:/etc/caddy:ro" caddy:2.10 caddy validate --adapter caddyfile --config /etc/caddy/$f 2>&1 | tail -n 1
    done

# GitHub Actions then checks, builds and deploys the tag to production (the only CI run there is;
# branch pushes run nothing). SKIP_LOCAL_CI=1 skips the local run (e.g. right after a green `just ci`).
# Run `just ci`, then tag main and push it to production: `just release v1.2.3`.
release tag:
    #!/usr/bin/env bash
    set -euo pipefail
    [[ "{{ tag }}" == v* ]] || { echo "the tag must start with v (e.g. v1.2.3)"; exit 1; }
    test "$(git rev-parse --abbrev-ref HEAD)" = main || { echo "release from main"; exit 1; }
    test -z "$(git status --porcelain)" || { echo "commit or stash your changes first"; exit 1; }
    if [ "${SKIP_LOCAL_CI:-}" != 1 ]; then just ci; fi
    git push origin main
    git tag -a "{{ tag }}" -m "{{ tag }}"
    git push origin "{{ tag }}"
    echo "watch: gh run watch \$(gh run list --workflow deploy.yml --limit 1 --json databaseId -q '.[0].databaseId')"

# Re-run the production deploy of an existing v* tag (e.g. after a failed run). `just deploy v1.2.3`
deploy tag:
    gh workflow run deploy.yml --ref {{ tag }}
    @echo "watch: gh run watch \$(gh run list --workflow deploy.yml --limit 1 --json databaseId -q '.[0].databaseId')"

# Push only the platform configuration (gateway, tunnel, units, backup scripts) and the landing page's
# files from this checkout to the VM and apply it. Needs a clean working tree.
deploy-config host="hetzner":
    #!/usr/bin/env bash
    set -euo pipefail
    test -z "$(git status --porcelain -- platform landing)" || { echo "commit platform/ and landing/ first"; exit 1; }
    rsync -az --delete platform landing {{ host }}:/opt/platform/src/
    ssh {{ host }} '/opt/platform/src/platform/deploy.sh config /opt/platform/src && /opt/platform/src/platform/deploy.sh smoke'

# What runs on the VM: current release of each app and the service states.
vm-status host="hetzner":
    ssh {{ host }} /opt/platform/src/platform/deploy.sh status

# Point an app (identity | baldosa-api | baldosa-web | finexito-api | finexito-web | cms-api | cms-web | store-api |
# store-web | admin-web | landing)
# back at its previous release.
rollback app host="hetzner":
    ssh {{ host }} /opt/platform/src/platform/deploy.sh rollback {{ app }}

# Backup + restore rehearsal against the dev stack (needs `just infra-up`): dump the dev database to
# MinIO, restore into a throwaway postgres:17, compare row counts. `just backup-rehearse pg/2026/12/24.dump`
# restores an existing object instead (R2_BACKUP_* from the environment, default local MinIO).
backup-rehearse key="":
    @if [ -n "{{ key }}" ]; then platform/backup/rehearse.sh --from-key "{{ key }}"; else platform/backup/rehearse.sh; fi
