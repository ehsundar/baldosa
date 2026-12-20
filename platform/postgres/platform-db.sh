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

# An app whose code name changed (ADR-0038: `finexito` → `todos`) keeps its data: its login role and its
# schema are renamed, with the migrations' record inside the schema, before ensure_platform_db would make
# empty new ones. Run it first; idempotent (nothing to do once the old names are gone, or if both exist,
# which it reports and leaves to a person). Renaming a role clears an MD5 password; SCRAM ones survive,
# and the callers set the password again anyway.
#
#   rename_platform_app <database> <role suffix> <old app> <new app>
rename_platform_app() {
    local db="$1" suffix="$2" old="$3" new="$4"
    local old_role="$old$suffix" new_role="$new$suffix"
    local has_old has_new
    has_old="$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$old_role'")"
    has_new="$(psql_root -At -c "SELECT 1 FROM pg_roles WHERE rolname = '$new_role'")"
    if [[ -n "$has_old" && -z "$has_new" ]]; then
        psql_root -c "ALTER ROLE \"$old_role\" RENAME TO \"$new_role\""
        log "renamed role $old_role to $new_role"
    elif [[ -n "$has_old" ]]; then
        log "both roles $old_role and $new_role exist: left as they are"
    fi
    [[ -n "$(psql_root -At -c "SELECT 1 FROM pg_database WHERE datname = '$db'")" ]] || return 0
    has_old="$(psql_root -d "$db" -At -c "SELECT 1 FROM pg_namespace WHERE nspname = '$old'")"
    has_new="$(psql_root -d "$db" -At -c "SELECT 1 FROM pg_namespace WHERE nspname = '$new'")"
    if [[ -n "$has_old" && -z "$has_new" ]]; then
        psql_root -d "$db" -c "ALTER SCHEMA \"$old\" RENAME TO \"$new\""
        log "$db: renamed schema $old to $new"
    elif [[ -n "$has_old" ]]; then
        log "$db: both schemas $old and $new exist: left as they are"
    fi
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
