# The app template

Every server app (identity, tiles, todos, cms, store, messaging, mosaic, stats, scribe, bus) is a library crate that implements
`kit::App`, and the one binary `baldosa` (`cli/`) runs it ([ADR-0033](../../docs/adr/0033-one-binary.md)); in
production every app runs in one process, `baldosa.service`
([ADR-0040](../../docs/adr/0040-one-process-in-production.md)). This page is
the template: follow it for a new app, and when an app differs, fix the app or this page.

## 1. Layout

```text
<app>/server/                 (identity: identity/)
  Cargo.toml                  library only: no [[bin]]; workspace dependencies (`dep.workspace = true`)
  sqlx.toml                   [common] database-url-var = "<APP>_DATABASE_URL"
  .sqlx/                      the offline query cache (`just sqlx-prepare`)
  config/default.toml         every key with its development value; compiled in
  migrations/                 SQL only (ADR-0009)
  src/lib.rs                  `pub struct App` + `impl kit::App`, `pub mod cli`
  src/config.rs               `Config` (serde, deny_unknown_fields), checks, problems
  src/cli.rs                  `Command` (clap) and what each command does
  src/jobs.rs                 the bus: subscriptions, schedules, handlers
  tests/                      integration tests (sqlx::test, as `<app>_dev`)
```

## 2. `kit::App`

```rust
impl kit::App for App {
    const NAME: &'static str = "store";              // config section, CLI name, schema and role
    const DEFAULTS: &'static str = config::DEFAULT_TOML;
    type Config = Config;
    type Command = cli::Command;

    fn config(figment: Figment) -> Result<Config, kit::ConfigError>;    // extract + validate
    async fn start(config: Config) -> anyhow::Result<Self>;             // pool, migrate_on_start, start-up tasks
    async fn serve(&self, shutdown: kit::Shutdown) -> anyhow::Result<()>;   // HTTP listeners only
    async fn consume(&self, shutdown: kit::Shutdown) -> anyhow::Result<()>; // bus + workers; may return at once
    async fn command(config: Config, command: cli::Command) -> anyhow::Result<ExitCode>;
}
```

- **`start`** does what both roles need, once per process: connect the pool (`[database]`), apply migrations
  when `database.migrate_on_start`, start-up tasks that must finish before anything answers. It must be
  safe to run in several processes at once (migrations take an advisory lock; start-up tasks are
  idempotent).
- **`serve`** binds the app's listeners (`[server] bind`, and an internal one on loopback for other apps'
  calls) and returns when `shutdown` fires, after a graceful stop. No bus, no background loops.
- **`consume`** builds the app's bus (`jobs::build`) and runs it until `shutdown`. Every piece of background
  work is a subscription or a schedule on the bus, never a loop or a queue table of the app's own
  (ADR-0041). An app with nothing to consume returns
  `Ok(())` at once. A worker that dies is an error: the process stops and systemd restarts it.
- Both roles are written so they can run in different processes: they share only the database. Anything
  they share in memory is built from the config in `start` (e.g. clients, templates).
- **`command`** runs one command and returns an exit code. It connects on its own (only the commands that
  need a database do) and never starts listeners.

## 3. Commands

```text
baldosa serve [app…] [--http] [--bus] run apps (all compiled in by default; both roles by default)
baldosa check [app…]                  load and validate each app's configuration, start nothing (default:
                                      the apps serve would run, `[serve] apps`)
baldosa <app> migrate                 every app: apply migrations and exit
baldosa <app> <management command>   tooling about the app itself: seed, keygen, gen-contracts, resend…
baldosa <app> admin <operation>       an operator's change to the app's data: grant, suspend, hide…
```

Commands are clap `Subcommand`s in the app's `cli.rs`, documented with `///` (that is the help). Commands
that change data take explicit flags and print what they did; checks exit 1 on a problem. In production:
`platform run <app> <command>…` (as the user `baldosa`, with the production configuration). Deploys run
`baldosa check` with the new binary before they restart anything.

## 4. Configuration

- `Config` is the app's section of one tree: `[<app>]` in a file, `BALDOSA_<APP>__KEY__SUB` in the
  environment. Layers, lowest first: `default.toml` → top-level `environment` → each `--config` file in
  order → `BALDOSA_…` variables. `Config` derives `Deserialize` with `deny_unknown_fields`.
- Every key has a development value in `default.toml`, so `baldosa serve` works with no file at all.
  Secrets in `default.toml` are empty or start with `dev-`; production refuses (or switches off the part
  that needs) a `dev-` or empty secret. Values two apps share (a link's secret, a URL) are written in both
  sections.
- Every cap is under `[limits]` ([tiles/docs/limits.md](../../tiles/docs/limits.md)); the bus's under `[bus]` and
  `[limits.bus]`.
- Problems that stop only one part are recorded as `Problem`s and logged at start (the app keeps
  running); only a config that cannot work at all is an error.
- Process-wide, top level: `environment` (`development` | `production`, also passed to every app),
  `[log] format = "pretty" | "json"`, `filter` (`RUST_LOG` wins), and `[serve] apps`, `http`, `bus`.

Files: `config/dev.toml` (development, committed), `config/secrets.toml` (development secrets, ignored by
Git, optional; `config/secrets.example.toml` shows its shape), `platform/config/production.toml`
(production without secrets, installed as `/etc/baldosa/production.toml`; its `[serve] apps` is what
production runs), and `/etc/baldosa/secrets.toml` on the VM, every app's keys (mode 640, root:`baldosa`;
`platform/config/secrets.example.toml`).

## 5. Logging and errors

- The binary installs the only subscriber. Apps log with `tracing` macros; the crate name is the target,
  so filters such as `info,store=debug` work in a process that runs several apps.
- `thiserror` for domain errors, `anyhow` at the edges (`start`, roles, commands); no `unwrap()` or
  `expect()` outside tests.

## 6. Ports and names

| App | Role and schema | Public | Internal (loopback) |
|---|---|---|---|
| identity | `identity` | 8081 | 8082 |
| tiles (Baldosa) | `tiles` | 8080 | 8090 |
| todos | `todos` | 8083 | — |
| cms | `cms` | 8084 | 8087 |
| store | `store` | 8085 | 8086 |
| messaging | `messaging` | 8088 | 8089 |
| mosaic (`mosaic/server`) | `mosaic` | 8092 | — |
| stats | `stats` | 8093 | — |
| scribe | `scribe` | 8094 | — |
| bus (`bus/server`, package `bus-app`) | `bus` (owns schema `bus`) | 8091 | — |

Every app has a schema named after it in the one database (`baldosa`; `baldosa_dev` in development, as
`<app>_dev`; [ADR-0034](../../docs/adr/0034-one-database-schema-per-app.md)), and `pub const SCHEMA` next to
its `connect`, which builds the pool with `kit::db::connect_options` (search path `<app>, public`). Its
`sqlx.toml` puts its migrations' record in `<app>._sqlx_migrations`. In production every app runs in
`baldosa.service` as the OS user `baldosa`, and its pool logs in as its own role over the Unix socket
through the peer map `baldosa` (`platform/postgres/peer-map.sh`), so it still sees only its own schema
and the bus. Each app keeps its own ports: one process, many listeners, the gateway unchanged. The bus app is the exception that proves the rule: it has no tables or queries
of its own (it works on schema `bus` through the bus crate), so no `sqlx.toml` or `.sqlx`.

## 7. A new app

1. A crate under `<app>/server/` laid out as in §1, a member of the root `Cargo.toml`.
2. `impl kit::App`; a feature `<app>` and one line in `cli/src/apps.rs`.
3. Its section in `platform/config/production.toml`, and its name in `[serve] apps` there when it should
   run in production (that is all it takes to start or stop it there, ADR-0040); its secrets in
   `platform/config/secrets.example.toml` (on the VM: `/etc/baldosa/secrets.toml`, no file of its own).
4. Its name in `apps` of `platform/postgres/dev-local.sh` (dev role and schema; `just db-roles`),
   `platform/postgres/setup-host.sh` (production role and schema) and `platform/postgres/peer-map.sh` (the
   peer map, so the one process may log in as its role). No OS user, unit or secrets file of its own.
   On the running VM, `platform/postgres/add-app.sh <app>` makes the production role and schema.
   **Release the binary before the app is in `[serve] apps` or has a section in `production.toml`**: an older
   binary refuses both, so a rollback would not start. Switch the app on afterwards with `just deploy-config`.
5. Its port in §6 and in `platform/caddy/Caddyfile`; its health at `/<app>/api/healthz` through the gateway,
   which `platform/deploy.sh` checks by itself (another path: a line in its `app_health`).
6. **People.** No users table ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md)): read the caller with
   `bui_server::gateway::Caller::from_headers`; store
   platform user ids as plain `uuid` columns, and subscribe to `identity.user.erased` (`kit::people::ERASED`) to forget them ([ADR-0070](../../docs/adr/0070-deleting-an-account.md)). Only if the app shows other people's names, add the `people`
   table documented in `kit::people`, subscribe `<app>.people` to `kit::people::TOPICS` with a handler that
   applies `kit::people::event`, and upsert the caller's row on writes. Facts only the app knows about a
   person go in a small table of its own keyed by the user id (Baldosa's `members`).
