#!/usr/bin/env bash
# Refreshes the bus's offline query cache (.sqlx); `--check` fails instead when the committed cache
# differs. BUS_DATABASE_URL names the bus's role and a database it can start from (baldosa_dev); the cache is
# built against a scratch database this script creates next to it, migrates (with psql) and drops, so the
# shared bus in baldosa_dev is never touched. The macros write the cache themselves (SQLX_OFFLINE_DIR), so
# no sqlx-cli is needed (sqlx.toml would need one built with `sqlx-toml`).
set -euo pipefail
cd "$(dirname "$0")"
: "${BUS_DATABASE_URL:?set BUS_DATABASE_URL (dev: postgres://bus_dev:bus_dev@db.vpn.internal:5432/baldosa_dev)}"

command -v psql >/dev/null || { echo "psql is required (brew install libpq / apt install postgresql-client)" >&2; exit 1; }
scratch="bus_prepare_$$"
scratch_url="${BUS_DATABASE_URL%/*}/$scratch"
psql "$BUS_DATABASE_URL" -X -q -v ON_ERROR_STOP=1 -c "CREATE DATABASE $scratch"
drop_scratch() { psql "$BUS_DATABASE_URL" -X -q -c "DROP DATABASE IF EXISTS $scratch" || true; }
trap drop_scratch EXIT
{
    echo "SET client_min_messages = warning;"
    cat migrations/*.sql
} | psql "$scratch_url" -X -q -v ON_ERROR_STOP=1

out="$(mktemp -d)"
trap 'rm -rf "$out"; drop_scratch' EXIT
# Force the macros to run again so every query is described and written.
cargo clean -q -p bus
BUS_DATABASE_URL="$scratch_url" SQLX_OFFLINE=false SQLX_OFFLINE_DIR="$out" cargo check -q --all-targets --all-features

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
