#!/usr/bin/env bash
# One environment's database: `baldosa`, `baldosa_staging` or `baldosa_dev`, with a schema per app and the
# shared bus (ADR-0034). Sourced by setup-host.sh, dev-dbs.sh and CI (.github/workflows/rust.yml); idempotent.
# Needs `psql_root` (psql as a superuser, extra arguments appended) and `log`.
#
#   ensure_platform_db <database> <role suffix> <apps…>
#
# For suffix "" (production) the roles are `identity`, `tiles`…; for "_dev" `identity_dev`, `tiles_dev`…
# Roles must exist (the caller creates them with the login it wants). Then, in the database:
#   - CONNECT only for the app roles and `bus<suffix>`, with CREATE (schemas: each app's migrations create
#     their schema if it is missing; CREATE SCHEMA IF NOT EXISTS asks for it even when it exists); nobody
#     may create in `public`; `btree_gist` lives in `public` for every schema;
#   - schema `<app>` owned by `<app><suffix>`, whose search_path is `<app>, public` (the apps set it too,
#     on their connections): an app's SQL stays unqualified and lands in its own schema; no rights on any
#     other app's schema (a grant there is a reviewed decision, docs/development.md "Cross-schema grants");
#   - schema `bus` owned by `bus<suffix>`; every app role is a member of it, so it can publish, consume and
#     run the bus's migrations (bus::migrate switches to the owning role).
# It never drops anything.

ensure_platform_db() {
    local db="$1" suffix="$2"
    shift 2
    local apps=("$@") app role bus_role="bus$suffix"

    if [[ -z "$(psql_root -At -c "SELECT 1 FROM pg_database WHERE datname = '$db'")" ]]; then
        psql_root -c "CREATE DATABASE \"$db\""
        log "created database $db"
    fi
    psql_root -d "$db" -c "SET client_min_messages = warning" \
        -c "REVOKE ALL ON DATABASE \"$db\" FROM PUBLIC" \
        -c "REVOKE CREATE ON SCHEMA public FROM PUBLIC" \
        -c "CREATE EXTENSION IF NOT EXISTS btree_gist SCHEMA public" \
        -c "GRANT CONNECT, TEMPORARY, CREATE ON DATABASE \"$db\" TO \"$bus_role\"" \
        -c "CREATE SCHEMA IF NOT EXISTS bus AUTHORIZATION \"$bus_role\"" \
        -c "ALTER SCHEMA bus OWNER TO \"$bus_role\"" \
        -c "ALTER ROLE \"$bus_role\" SET search_path = bus, public"
    for app in "${apps[@]}"; do
        role="$app$suffix"
        psql_root -d "$db" -c "SET client_min_messages = warning" \
            -c "GRANT CONNECT, TEMPORARY, CREATE ON DATABASE \"$db\" TO \"$role\"" \
            -c "CREATE SCHEMA IF NOT EXISTS \"$app\" AUTHORIZATION \"$role\"" \
            -c "ALTER SCHEMA \"$app\" OWNER TO \"$role\"" \
            -c "ALTER ROLE \"$role\" SET search_path = \"$app\", public" \
            -c "GRANT \"$bus_role\" TO \"$role\""
    done
    log "$db: schemas ${apps[*]} and bus"
}

# sqlx::test keeps its list of throwaway databases in a schema of the database it starts from. Every app
# role starts from the same one, so the schema belongs to a group they share (the statements are sqlx's own,
# which then find everything in place).
#
#   ensure_sqlx_test_schema <database> <group role>
ensure_sqlx_test_schema() {
    local db="$1" group="$2"
    psql_root -d "$db" -c "SET client_min_messages = warning" \
        -c "CREATE SCHEMA IF NOT EXISTS _sqlx_test AUTHORIZATION \"$group\"" \
        -c "SET ROLE \"$group\"" \
        -c "CREATE TABLE IF NOT EXISTS _sqlx_test.databases (db_name text PRIMARY KEY, test_path text NOT NULL, created_at timestamptz NOT NULL DEFAULT now())" \
        -c "CREATE INDEX IF NOT EXISTS databases_created_at ON _sqlx_test.databases (created_at)" \
        -c "CREATE SEQUENCE IF NOT EXISTS _sqlx_test.database_ids"
}
