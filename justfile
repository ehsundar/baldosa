# Task runner for the whole repository (one Cargo workspace and one binary, `baldosa`: ADR-0033; the web apps, the platform, the landing page). `just` lists recipes; see docs/development.md and docs/runbooks/local-development.md.

set dotenv-load := true
set shell := ["bash", "-euo", "pipefail", "-c"]

# The development database (ADR-0036, ADR-0034): `baldosa_dev` in the local `postgres` container
# (`just db-up`), on 127.0.0.1:55432, a schema per app; each app logs in as `<app>_dev`
# (platform/postgres/dev-local.sh). Running apps take their URL from their compiled-in defaults (override in
# config/secrets.toml); tests take DATABASE_URL, set per crate below. DEV_PG (host:port) points the recipes
# at another Postgres with the same roles. Never a production or staging database, and never port 5432 on
# the VM (production's).
pg := env("DEV_PG", "localhost:55432")

compose := "docker compose -f tiles/infra/docker-compose.dev.yml"
web_pkg := "tiles/clients/web/package.json"

# The one binary (ADR-0033) with the development configuration: config/dev.toml, then config/secrets.toml
# when it exists (kit/docs/app-template.md §4).
cfg := "--config config/dev.toml" + if path_exists("config/secrets.toml") == "true" { " --config config/secrets.toml" } else { "" }
baldosa := "cargo run -q -p baldosa -- " + cfg

# List recipes.
default:
    @just --list

# Each app's role on the dev database, for its tests (`sqlx::test` makes a throwaway database per test).
identity_db := "postgres://identity_dev:identity_dev@" + pg + "/baldosa_dev"
tiles_db := "postgres://tiles_dev:tiles_dev@" + pg + "/baldosa_dev"
todos_db := "postgres://todos_dev:todos_dev@" + pg + "/baldosa_dev"
cms_db := "postgres://cms_dev:cms_dev@" + pg + "/baldosa_dev"
store_db := "postgres://store_dev:store_dev@" + pg + "/baldosa_dev"
messaging_db := "postgres://messaging_dev:messaging_dev@" + pg + "/baldosa_dev"
stats_db := "postgres://stats_dev:stats_dev@" + pg + "/baldosa_dev"
scribe_db := "postgres://scribe_dev:scribe_dev@" + pg + "/baldosa_dev"
mosaic_db := "postgres://mosaic_dev:mosaic_dev@" + pg + "/baldosa_dev"
# The bus's role: its tests start from baldosa_dev; its offline cache is prepared in a scratch database.
bus_db := "postgres://bus_dev:bus_dev@" + pg + "/baldosa_dev"

# Run everything locally behind the gateway on http://localhost:8000/tiles/, /todos/, /c/, /store/
# and /admin/: infra, migrations, every app in one `baldosa serve` process (identity's dev sign-in and
# Baldosa's dev tools on, config/dev.toml) and the web apps' dev servers.
dev: infra-up migrate
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    {{ baldosa }} serve &
    pnpm -C todos/web dev &
    pnpm -C cms/web dev &
    pnpm -C store/web dev &
    pnpm -C admin/web dev &
    pnpm -C mosaic/web dev &
    pnpm -C scribe/web dev &
    pnpm -C tiles/clients/web dev &
    wait

# Run some apps only, e.g. `just serve tiles identity`, or one role: `just serve store --bus`.
serve *args:
    {{ baldosa }} serve {{ args }}

# Run one app's command: `just run store admin check-ledger`, `just run identity admin roles`.
run *args:
    {{ baldosa }} {{ args }}

# The device (mosaic/docs/development.md; needs ESP-IDF): `just device run os`, `just device shot`.
[positional-arguments]
device *args:
    cd mosaic/device && ./dev "$@"

# Run only Baldosa's API (http://localhost:8080; tiles, with its dev tools).
api:
    {{ baldosa }} serve tiles

# Run only Tasks' server (:8083) and web app (:5174); through the gateway: http://localhost:8000/todos/.
todos:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    {{ baldosa }} serve todos &
    pnpm -C todos/web dev &
    wait

# Run only the CMS's server (:8084) and web app (:5175); through the gateway: http://localhost:8000/c/
# (and every app's /pages/…). Load the showcase content once with `just cms-seed`.
cms:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    {{ baldosa }} serve cms &
    pnpm -C cms/web dev &
    wait

# Run only the store's server (:8085 public, :8086 internal) and web app (:5177); through the gateway:
# http://localhost:8000/store/. Load the demo catalogue once with `just store-seed`. Payments use the dev
# provider (store/docs/store.md §12); Baldosa (tiles, :8090 internal) must run for its grants to be delivered.
store:
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    {{ baldosa }} serve store &
    pnpm -C store/web dev &
    wait

# Messaging has no web app: its admin is a section of the admin site (http://localhost:8000/admin/).
# Run only the messaging service (:8088 public, :8089 internal; messaging/docs/messaging.md).
messaging:
    {{ baldosa }} serve messaging

# Run only the bus app (:8091; bus/docs/bus.md §4): the admin site's Bus section and the bus's upkeep.
bus:
    {{ baldosa }} serve bus

# Run only the admin site's shell (:5176); through the gateway: http://localhost:8000/admin/. It shows the
# section of every app that is running (`just dev` runs them all); grant yourself `admin` with `just grant`.
admin:
    pnpm -C admin/web dev

# Load the CMS's showcase content (cms/server/seed/) and publish it; `just cms-seed --overwrite` replaces it.
cms-seed *args:
    {{ baldosa }} cms seed {{ args }}

# Load the store's demo catalogue (store/docs/store.md §13); arguments go to `baldosa store seed`.
store-seed *args:
    {{ baldosa }} store seed {{ args }}

# Grant a role (admin, platform.admin, cms.editor, tiles.admin, todos.admin, store.admin,
# messaging.admin, bus.admin, member; identity/config/default.toml) to a local user.
grant email role:
    {{ baldosa }} identity admin grant {{ email }} {{ role }}

# Run only the identity service (:8081 public, :8082 internal), with the dev sign-in.
identity:
    {{ baldosa }} serve identity

# The old development database on the VM's PostgreSQL (ADR-0032, superseded by ADR-0036: development uses
# the local container now). Kept until that database is dropped; re-asserts its schemas and roles.
dev-dbs host="hetzner":
    cat platform/postgres/platform-db.sh platform/postgres/dev-dbs.sh | ssh {{ host }} 'sudo bash -s'
    ssh {{ host }} 'sudo bash -s' < platform/postgres/owner-role.sh

# Create (or with --rotate, re-key) the `owner` login: every database, full rights, VPN only (ADR-0032 §6).
# The password goes to /root/platform-db-credentials on the VM: `ssh hetzner grep owner: /root/platform-db-credentials`.
owner-role *args:
    ssh hetzner 'sudo bash -s -- {{ args }}' < platform/postgres/owner-role.sh

# See docs/runbooks/local-development.md.
# First-time setup of a machine or worktree: Git hooks, web dependencies, infrastructure, every schema,
# showcase content.
setup: hooks infra-up migrate
    pnpm install --frozen-lockfile
    {{ baldosa }} cms seed

# Use the repository's Git hooks (.githooks): pre-commit scans staged changes for secrets with gitleaks.
hooks:
    git config core.hooksPath .githooks

# Start only the development database (127.0.0.1:55432; created with every app's role on first start).
db-up:
    {{ compose }} up -d --wait postgres

# Create any missing `<app>_dev` role and schema again (after adding an app to platform/postgres/dev-local.sh).
db-roles: db-up
    {{ compose }} exec -T postgres bash /baldosa/postgres/dev-local.sh

# Check that the development database answers.
db-check:
    @pg_isready -q -h "{{ trim_end_match(pg, ':' + replace_regex(pg, '^.*:', '')) }}" -p "{{ replace_regex(pg, '^.*:', '') }}" -t 5 || { echo "dev Postgres at {{ pg }} does not answer: run \`just db-up\`"; exit 1; }

# psql as an app's role on the development database: `just db-psql cms`.
db-psql app="tiles":
    psql "postgres://{{ app }}_dev:{{ app }}_dev@{{ pg }}/baldosa_dev"

# Throw the development database away and make it again, empty, with every role and schema (local data only).
db-recreate:
    {{ compose }} rm -sf postgres
    docker volume rm -f baldosa_devdb
    just db-up migrate

# Then use the dev sign-in with that email (docs/runbooks/local-development.md).
# A person in the dev identity with a role, before they ever sign in: `just dev-user me@example.test cms.editor`.
dev-user email role:
    {{ baldosa }} identity admin invite {{ email }}
    {{ baldosa }} identity admin grant {{ email }} {{ role }}

# Run only the web client (http://localhost:5173/tiles/; through the gateway: http://localhost:8000/tiles/).
web:
    @if [ -f {{ web_pkg }} ]; then pnpm -C tiles/clients/web dev; else echo "tiles/clients/web does not exist yet"; exit 1; fi

# The BUI gallery on http://localhost:5180: every conformance fixture rendered by @ehsandar/bui.
gallery:
    pnpm -C bui/web dev

# Print a BUI document screen to PDF in headless Chrome and check it is one clean A4 page (ADR-0035);
# `just print-check --out /tmp/print` keeps the PDF and a picture. Needs Chrome ($CHROME_PATH).
print-check *args:
    pnpm -C bui/web print-check {{ args }}

# Start the development database, MinIO and the gateway (compose project `baldosa`) and create the buckets.
infra-up:
    {{ compose }} up -d --wait postgres minio gateway
    {{ compose }} run --rm minio-init

# Stop the local infrastructure (data volumes are kept).
infra-down:
    {{ compose }} down

# Apply pending migrations to every app's schema in baldosa_dev, and the bus's (the `sqlx` macros check
# queries against them).
migrate:
    # Offline build: the query cache must not depend on the migrations this recipe is about to apply.
    for app in identity tiles todos cms store messaging mosaic stats scribe bus; do SQLX_OFFLINE=true {{ baldosa }} $app migrate; done

# New sequential SQL migration for Baldosa: just migration-add create_rentals
migration-add name:
    sqlx migrate add --sequential --source tiles/server/migrations {{ name }}

# Drop Baldosa's schema (`tiles` in baldosa_dev, nothing else), migrate it again and seed it.
db-reset:
    psql "{{ tiles_db }}" -X -q -v ON_ERROR_STOP=1 -c "DROP SCHEMA IF EXISTS tiles CASCADE"
    SQLX_OFFLINE=true {{ baldosa }} tiles migrate
    just seed

# Seed a demo world (64 × 64, ~300 listings) and publish it to MinIO; `just seed --reset` recreates it.
# Needs `just infra-up`. Flags: --width --height --members --listings --rng-seed (see docs/development.md §6).
seed *args:
    {{ baldosa }} tiles seed {{ args }}

# Regenerate the committed contracts (bui/contracts/, tiles/contracts/) and the web client's types.
gen:
    cargo run -q -p bui --bin bui-contracts
    {{ baldosa }} tiles gen-contracts --out-dir tiles/contracts
    pnpm -C bui/web gen
    pnpm -C tiles/clients/web gen

# Fail if the committed contracts differ from what the server generates.
gen-check:
    cargo run -q -p bui --bin bui-contracts -- --check
    pnpm -C bui/web gen:check
    {{ baldosa }} tiles gen-contracts --check --out-dir tiles/contracts

# Refresh the apps' sqlx offline query caches (<app>/.sqlx; commit the result), against each app's dev
# database (its sqlx.toml names the variable; .cargo/config.toml sets it). `just sqlx-prepare --check`
# fails instead when a committed cache differs. `just sqlx-prepare store` does one app.
sqlx-prepare *args:
    #!/usr/bin/env bash
    set -euo pipefail
    check=0; apps=()
    for a in {{ args }}; do if [ "$a" = --check ]; then check=1; else apps+=("$a"); fi; done
    [ ${#apps[@]} -gt 0 ] || apps=(identity tiles todos cms store messaging mosaic stats scribe)
    # A case, not an associative array: macOS ships bash 3.2.
    dir_of() { case "$1" in identity) echo identity ;; tiles|todos|cms|store|messaging|mosaic|stats|scribe) echo "$1/server" ;; *) echo "unknown app $1" >&2; return 1 ;; esac; }
    for app in "${apps[@]}"; do
        d="$(dir_of "$app")"
        out="$(mktemp -d)"
        # Build the dependencies first without the cache directory: a dependency rebuilt for this app's
        # features (the bus crate, in CI) would otherwise write its own queries into it.
        SQLX_OFFLINE=false cargo check -q -p "$app" --all-targets
        # Force the macros to run again so every query is described and written.
        cargo clean -q -p "$app"
        SQLX_OFFLINE=false SQLX_OFFLINE_DIR="$out" cargo check -q -p "$app" --all-targets
        if [ "$check" = 1 ]; then
            diff -r "$out" "$d/.sqlx" >/dev/null || { echo "$d/.sqlx is out of date: run \`just sqlx-prepare $app\`" >&2; diff -r "$out" "$d/.sqlx" >&2 || true; rm -rf "$out"; exit 1; }
            echo "$d/.sqlx is up to date"
        else
            rm -rf "$d/.sqlx" && cp -r "$out" "$d/.sqlx"
            echo "$d/.sqlx refreshed ($(ls "$d/.sqlx" | wc -l | tr -d ' ') queries)"
        fi
        rm -rf "$out"
    done

# Refresh the bus crate's offline query cache in bus/.sqlx (commit the result), from a scratch database it
# creates and drops (never baldosa_dev's bus).
bus-prepare:
    BUS_DATABASE_URL="{{ bus_db }}" bus/prepare.sh

# Formatting, lints, sqlx caches, contracts, and web typecheck + lint (part of `just ci`).
check:
    cargo fmt --all --check
    # Offline: every query must be in the committed caches.
    SQLX_OFFLINE=true cargo clippy --workspace --all-targets --all-features -- -D warnings
    BUS_DATABASE_URL="{{ bus_db }}" bus/prepare.sh --check
    just sqlx-prepare --check
    pnpm -C bui/web typecheck && pnpm -C bui/web lint
    pnpm -C todos/web typecheck && pnpm -C todos/web lint
    pnpm -C cms/web typecheck && pnpm -C cms/web lint
    pnpm -C store/web typecheck && pnpm -C store/web lint
    pnpm -C admin/web typecheck && pnpm -C admin/web lint
    pnpm -C mosaic/web typecheck && pnpm -C mosaic/web lint
    pnpm -C scribe/web typecheck && pnpm -C scribe/web lint
    pnpm -C tiles/clients/web typecheck && pnpm -C tiles/clients/web lint
    just gen-check
    python3 scripts/test_scripts.py

# All tests: Rust (unit + integration against each crate's dev database; `sqlx::test` makes a throwaway
# database per test) and web. One cargo invocation per database (DATABASE_URL is read at run time).
test:
    cargo test -p kit -p baldosa -p tiles-core -p bui -p media -p messaging-client
    cargo test -p bui-server --all-features
    DATABASE_URL="{{ bus_db }}" cargo test -p bus --all-features
    DATABASE_URL="{{ bus_db }}" cargo test -p bus-app
    DATABASE_URL="{{ identity_db }}" cargo test -p identity
    DATABASE_URL="{{ tiles_db }}" cargo test -p tiles
    DATABASE_URL="{{ todos_db }}" cargo test -p todos
    DATABASE_URL="{{ cms_db }}" cargo test -p cms
    DATABASE_URL="{{ store_db }}" cargo test -p store
    DATABASE_URL="{{ messaging_db }}" cargo test -p messaging
    DATABASE_URL="{{ mosaic_db }}" cargo test -p mosaic
    DATABASE_URL="{{ stats_db }}" cargo test -p stats
    DATABASE_URL="{{ scribe_db }}" cargo test -p scribe
    pnpm -C bui/web test
    pnpm -C tiles/clients/web test
    just test-device

# Format Rust code (the whole workspace).
fmt:
    cargo fmt --all

# Checks and tests only for what changed since origin/main, and for what depends on it (scripts/check-changed.py).
# `just check-changed --list` only says what would run; `just check-changed HEAD` looks at uncommitted work alone.
check-changed *args:
    @python3 scripts/check-changed.py {{ args }}

# The tests of the device's code that run on this computer (mosaic/docs/development.md): the system, its libraries, the apps in C.
test-device:
    #!/usr/bin/env bash
    set -euo pipefail
    # From ESP-IDF's component manager, not in Git: `just device build os` fetches it.
    if [ ! -d mosaic/device/os/managed_components ]; then echo "NOT RUN: the device's tests (no mosaic/device/os/managed_components)"; exit 0; fi
    for t in $(cd mosaic/device && ls -d os/test components/*/test apps/*/test); do just device test "$(basename "$(dirname "$t")")"; done

# A second folder for a session that writes code while another one does; costs almost no disk (scripts/worktree.sh).
worktree name:
    @scripts/worktree.sh new {{ name }}

# Merge that folder's commits into main (fast-forward only) and remove it.
worktree-done name:
    @scripts/worktree.sh done {{ name }}

# Give disk space back: old build files (scripts/tidy.sh). `just tidy --all` removes all of target/.
tidy *args:
    @scripts/tidy.sh {{ args }}

# Where the work stands: uncommitted, not pushed, not released, the last deploys, worktrees, disk.
state:
    @scripts/state.sh

# Production builds of every web app (what deploy.yml ships); catches build-only errors.
build-web:
    pnpm -C bui/web build
    pnpm -C tiles/clients/web build
    pnpm -C todos/web build
    pnpm -C cms/web build
    pnpm -C store/web build
    pnpm -C admin/web build
    pnpm -C mosaic/web build
    pnpm -C scribe/web build

# Needs the dev databases (`just db-check`) and MinIO (`just infra-up`); MinIO tests fail instead of
# skipping, as in CI. Pushes run no CI, so run this before pushing and before `just release`.
# Everything the GitHub check workflows run, locally.
ci: db-check infra-up
    just check
    REQUIRE_MINIO_TESTS=1 just test
    just build-web
    just print-check --if-chrome

# --- Production (platform/docs/infrastructure.md, platform/docs/runbooks/deploy.md) ---------------------------------

# `just r2-apply --dry-run` prints the wrangler commands instead of running them.
# Create / re-assert the Cloudflare R2 buckets described in platform/r2/buckets.json (needs `wrangler login`).
r2-apply *args:
    platform/r2/apply.sh {{ args }}

# Validate the gateway configuration (production and local) with Caddy in Docker, and that every rule can be reached.
caddy-check:
    #!/usr/bin/env bash
    set -euo pipefail
    for f in Caddyfile Caddyfile.dev; do
        docker run --rm -v "$PWD/platform/caddy:/etc/caddy:ro" caddy:2.10 caddy validate --adapter caddyfile --config /etc/caddy/$f 2>&1 | tail -n 1
        docker run --rm -v "$PWD/platform/caddy:/etc/caddy:ro" caddy:2.10 caddy adapt --adapter caddyfile --config /etc/caddy/$f 2>/dev/null | scripts/caddy_order.py $f
    done

# The fallback for releasing: a `v*` tag does it on GitHub (ADR-0052). Check, build and deploy the checked-out `main`
# to production from this machine (platform/release.sh). SKIP_LOCAL_CI=1 skips `just ci` (right after a green run); RELEASE_ONLY=build builds the
# bundle without deploying it. A changed mosaic firmware goes with it: FIRMWARE_NOTES="what is new", or
# SKIP_FIRMWARE=1. `just release` (the VM) or `just release <ssh host>`.
release host="hetzner":
    platform/release.sh {{ host }}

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

# Point a release (baldosa, the binary of every app | tiles-web | todos-web | cms-web | store-web |
# admin-web | mosaic-web | landing) back at its previous one.
rollback app host="hetzner":
    ssh {{ host }} /opt/platform/src/platform/deploy.sh rollback {{ app }}

# Backup + restore rehearsal against the dev stack (needs `just infra-up`): dump the dev database to
# MinIO, restore into a throwaway postgres:17, compare row counts. `just backup-rehearse pg/2026/12/24.dump`
# restores an existing object instead (R2_BACKUP_* from the environment, default local MinIO).
backup-rehearse key="":
    @if [ -n "{{ key }}" ]; then platform/backup/rehearse.sh --from-key "{{ key }}"; else platform/backup/rehearse.sh; fi
