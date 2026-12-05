# Baldosa task runner. `just` lists recipes; see docs/10-development.md and docs/runbooks/local-development.md.

set dotenv-load := true
set shell := ["bash", "-euo", "pipefail", "-c"]

# Local default, overridden by the environment or .env (cp .env.example .env).
export DATABASE_URL := env("DATABASE_URL", "postgres://baldosa:baldosa@localhost:5432/baldosa")

compose := "docker compose -f infra/docker-compose.dev.yml"
web_pkg := "clients/web/package.json"

# List recipes.
default:
    @just --list

# Identity service database (local; its migrations run when it starts).
identity_db := "postgres://identity:identity@localhost:5432/identity"

# Run everything locally behind the gateway on http://localhost:8000/baldosa/: infra, migrations, the
# identity service (:8081/:8082, dev sign-in on), the API on :8080 and the web client on :5173.
# BALDOSA_DEV_AUTH=1 (dev tools in the API) unless the environment already sets it.
dev: infra-up migrate
    #!/usr/bin/env bash
    set -euo pipefail
    trap 'trap - INT TERM EXIT; kill 0 2>/dev/null || true' INT TERM EXIT
    (cd identity && DATABASE_URL="{{ identity_db }}" IDENTITY_DEV_AUTH="${IDENTITY_DEV_AUTH:-true}" cargo run -- serve) &
    (cd server && BALDOSA_DEV_AUTH="${BALDOSA_DEV_AUTH:-1}" cargo run --bin baldosa -- serve) &
    if [ -f {{ web_pkg }} ]; then
        pnpm -C clients/web dev &
    else
        echo "clients/web not found: running the API only"
    fi
    wait

# Run only the API (http://localhost:8080), with the dev sign-in enabled unless BALDOSA_DEV_AUTH is set.
api:
    cd server && BALDOSA_DEV_AUTH="${BALDOSA_DEV_AUTH:-1}" cargo run --bin baldosa -- serve

# Run only the identity service (:8081 public, :8082 internal), with the dev sign-in.
identity:
    cd identity && DATABASE_URL="{{ identity_db }}" IDENTITY_DEV_AUTH="${IDENTITY_DEV_AUTH:-true}" cargo run -- serve

# Create the identity role and database in an existing dev volume (fresh volumes get them automatically).
identity-db:
    {{ compose }} exec -T postgres psql -U baldosa -d baldosa -v ON_ERROR_STOP=1 < infra/postgres/dev-init.sql

# Run only the web client (http://localhost:5173/baldosa/; through the gateway: http://localhost:8000/baldosa/).
web:
    @if [ -f {{ web_pkg }} ]; then pnpm -C clients/web dev; else echo "clients/web does not exist yet"; exit 1; fi

# Start Postgres, MinIO and the gateway (shared by every worktree: compose project `baldosa`) and create
# the buckets.
infra-up:
    {{ compose }} up -d --wait postgres minio gateway
    {{ compose }} run --rm minio-init

# Stop the local infrastructure (data volumes are kept).
infra-down:
    {{ compose }} down

# Apply pending database migrations.
migrate:
    # Offline build: the query cache must not depend on the migrations this recipe is about to apply.
    cd server && SQLX_OFFLINE=true cargo run -q --bin baldosa -- migrate

# New sequential SQL migration: just migration-add create_rentals
migration-add name:
    cd server && sqlx migrate add --sequential {{ name }}

# Drop, recreate and migrate the local database, then seed it.
db-reset:
    cd server && sqlx database reset -y
    just seed

# Seed a demo world (64 × 64, ~300 listings) and publish it to MinIO; `just seed --reset` recreates it.
# Needs `just infra-up`. Flags: --width --height --members --listings --rng-seed (see docs/10-development.md §6).
seed *args:
    cd server && cargo run -q --bin baldosa -- seed {{ args }}

# Regenerate contracts/ from the server (and client types, once clients/web exists).
gen:
    cd server && cargo run -q --bin baldosa -- gen-contracts --out-dir ../contracts
    @if [ -f {{ web_pkg }} ]; then pnpm -C clients/web gen; fi

# Fail if the committed contracts differ from what the server generates.
gen-check:
    cd server && cargo run -q --bin baldosa -- gen-contracts --check --out-dir ../contracts

# Refresh the sqlx offline query cache in server/.sqlx (commit the result).
sqlx-prepare:
    cd server && cargo sqlx prepare --workspace -- --all-targets

# Everything CI checks: formatting, lints, sqlx cache, contracts, and web typecheck + lint.
check:
    cd server && cargo fmt --all --check
    cd server && cargo clippy --all-targets -- -D warnings
    cd server && cargo sqlx prepare --workspace --check -- --all-targets
    cd identity && cargo fmt --all --check
    cd identity && cargo clippy --all-targets -- -D warnings
    cd identity && DATABASE_URL="{{ identity_db }}" cargo sqlx prepare --check -- --all-targets
    just gen-check
    @if [ -f {{ web_pkg }} ]; then pnpm -C clients/web typecheck && pnpm -C clients/web lint; else echo "clients/web not found: skipping web checks"; fi

# All tests: Rust (unit + integration against local Postgres) and, if present, web.
test:
    cd server && cargo test
    cd identity && DATABASE_URL="{{ identity_db }}" cargo test
    @if [ -f {{ web_pkg }} ]; then pnpm -C clients/web test; else echo "clients/web not found: skipping web tests"; fi

# Format Rust code.
fmt:
    cd server && cargo fmt --all

# --- Production preparation (docs/09-infrastructure.md, docs/runbooks/) ------------------------------

# Build the production API image locally (same Dockerfile CI pushes to GHCR).
docker-build tag="baldosa-api:local":
    docker build -f server/Dockerfile -t {{ tag }} .

# `just r2-apply --dry-run` prints the wrangler commands instead of running them.
# Create / re-assert the Cloudflare R2 buckets described in infra/r2/buckets.json (needs `wrangler login`).
r2-apply *args:
    infra/r2/apply.sh {{ args }}

# Copies the sources over SSH, builds the identity, API, web and backup images natively on the VM
# (memory-capped, low priority), copies the compose files, Caddyfile and tunnel ingress, restarts the
# platform stack and then Baldosa, and waits for /readyz through the gateway.
# Needs a clean working tree. See docs/runbooks/deploy.md.
# Deploy the current commit to the VM without GitHub.
deploy-vm host="hetzner":
    #!/usr/bin/env bash
    set -euo pipefail
    test -z "$(git status --porcelain)" || { echo "commit or stash your changes first"; exit 1; }
    tag=$(git rev-parse --short HEAD)
    ssh {{ host }} 'mkdir -p /opt/baldosa/src/clients /opt/baldosa/src/infra /opt/platform/cloudflared'
    rsync -az --delete --exclude target --exclude '.env*' server identity .dockerignore {{ host }}:/opt/baldosa/src/
    rsync -az --delete infra/backup infra/web {{ host }}:/opt/baldosa/src/infra/
    rsync -az --delete contracts {{ host }}:/opt/baldosa/src/
    rsync -az --delete --exclude node_modules --exclude dist --exclude .wrangler clients/web {{ host }}:/opt/baldosa/src/clients/
    scp -q infra/docker-compose.yml {{ host }}:/opt/baldosa/docker-compose.yml
    scp -q infra/platform/docker-compose.yml infra/platform/Caddyfile {{ host }}:/opt/platform/
    scp -q infra/platform/cloudflared/config.yml {{ host }}:/opt/platform/cloudflared/config.yml
    ssh {{ host }} "set -e; cd /opt/baldosa/src
      docker buildx inspect baldosa-builder >/dev/null 2>&1 || docker buildx create --name baldosa-builder \
        --driver docker-container --driver-opt memory=2200m,memory-swap=2200m,cpu-shares=256
      nice -n 15 docker buildx build --builder baldosa-builder --platform linux/amd64 \
        -t identity:$tag --load identity
      nice -n 15 docker buildx build --builder baldosa-builder --platform linux/amd64 \
        -f server/Dockerfile -t baldosa-api:$tag --load .
      nice -n 15 docker buildx build --builder baldosa-builder -t baldosa-backup:$tag --load infra/backup
      nice -n 15 docker buildx build --builder baldosa-builder --platform linux/amd64 \
        -f infra/web/Dockerfile -t baldosa-web:$tag --load .
      cd /opt/platform && IDENTITY_IMAGE=identity IDENTITY_TAG=$tag BACKUP_IMAGE=baldosa-backup BACKUP_TAG=$tag \
        docker compose up -d --remove-orphans
      docker compose restart caddy cloudflared
      cd /opt/baldosa && API_IMAGE=baldosa-api API_TAG=$tag WEB_IMAGE=baldosa-web WEB_TAG=$tag \
        docker compose up -d --remove-orphans"
    for i in $(seq 1 30); do
        curl -fsS -o /dev/null https://ehsandar.dev/baldosa/api/readyz && { echo "deployed $tag"; exit 0; }
        sleep 3
    done
    echo "/readyz not ready after 90 s: ssh {{ host }} 'cd /opt/baldosa && docker compose logs api'"; exit 1

# Validate the production compose file with the placeholder env file.
prod-config:
    docker compose -f infra/docker-compose.yml --env-file infra/.env.production.example config --quiet
    @echo "infra/docker-compose.yml: OK"
    docker compose -f infra/platform/docker-compose.yml --env-file infra/platform/.env.example config --quiet
    @echo "infra/platform/docker-compose.yml: OK"

# Backup + restore rehearsal against the dev stack (needs `just infra-up`): dump the dev database to
# MinIO, restore into a throwaway postgres:17, compare row counts. `just backup-rehearse pg/2026/12/24.dump`
# restores an existing object instead (R2_BACKUP_* from the environment, default local MinIO).
backup-rehearse key="":
    @if [ -n "{{ key }}" ]; then infra/backup/rehearse.sh --from-key "{{ key }}"; else infra/backup/rehearse.sh; fi
