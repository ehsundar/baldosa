#!/usr/bin/env bash
# Refreshes the bus's offline query cache (.sqlx) from the database in BUS_DATABASE_URL; `--check` fails
# instead when the committed cache differs. That database is throwaway: schema `bus` is dropped and
# rebuilt from migrations/ each time (with psql, or the dev compose stack's psql). The macros write the
# cache themselves (SQLX_OFFLINE_DIR), so no sqlx-cli is needed (sqlx.toml would need one built with
# `sqlx-toml`).
set -euo pipefail
cd "$(dirname "$0")"
: "${BUS_DATABASE_URL:?set BUS_DATABASE_URL (local: postgres://bus:bus@localhost:5432/bus)}"

if command -v psql >/dev/null; then
    run_psql() { psql "$BUS_DATABASE_URL" -q -v ON_ERROR_STOP=1 "$@"; }
else
    run_psql() {
        docker compose -f ../baldosa/infra/docker-compose.dev.yml exec -T postgres \
            psql -U bus -d bus -q -v ON_ERROR_STOP=1 "$@"
    }
fi
{
    echo "SET client_min_messages = warning;"
    echo "DROP SCHEMA IF EXISTS bus CASCADE;"
    cat migrations/*.sql
} | run_psql

out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
# Force the macros to run again so every query is described and written.
cargo clean -q -p bus
SQLX_OFFLINE=false SQLX_OFFLINE_DIR="$out" cargo check -q --all-targets --all-features

if [ "${1:-}" = "--check" ]; then
    if ! diff -r "$out" .sqlx >/dev/null; then
        echo "bus/.sqlx is out of date: run \`just bus-prepare\` and commit the result" >&2
        diff -r "$out" .sqlx >&2 || true
        exit 1
    fi
    echo "bus/.sqlx is up to date"
else
    rm -rf .sqlx
    cp -r "$out" .sqlx
    echo "bus/.sqlx refreshed ($(ls .sqlx | wc -l | tr -d ' ') queries)"
fi
