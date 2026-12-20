# ADR-0033 · One binary, `baldosa`, runs every app; Baldosa's code becomes `tiles`

- **Status:** Accepted; "each app keeps its own database" superseded by [ADR-0034](0034-one-database-schema-per-app.md) (its own schema and role); the naming in point 7 (what stays `baldosa`) superseded by [ADR-0038](0038-code-names-apart-from-product-labels.md); point 6 (one process per app in production) superseded by [ADR-0040](0040-one-process-in-production.md)
- **Date:** 2026-12-18

## Context

Every server app was its own Cargo workspace with its own binary, lockfile, toolchain file, `target/`
directory and command line: `identity`, `baldosa` (the wall), `todos`, `cms`, `store`, `messaging`. Each
`main.rs` did the same three things in its own way: load its config (`<APP>_` environment variables over a
compiled-in `default.toml`), set up logging, and run HTTP listeners and its bus together in one `serve`.

That cost us twice:

- **Builds.** Shared dependencies (tokio, axum, sqlx, rustls…) were compiled once per app, into one
  `target/` per app: about 12 GB for a full `just ci` on the VM, which filled the disk that production's
  PostgreSQL writes to (three times on 2026-12-17).
- **Shape.** Nothing said what an app is. Adding one meant copying another app's `main.rs`, and moving an
  app's bus work to another process, or several apps into one, was not possible without code changes.

Also, "Baldosa" names both the product (the wall at `/tiles`) and, in code, only one of the six apps
inside a repository that is itself called `baldosa`.

## Decision

1. **One Cargo workspace at the repository root**, one `Cargo.lock`, one `rust-toolchain.toml`, one
   `target/`. Every Rust crate is a member.
2. **One binary, `baldosa`** (crate `cli/`), a router in the style of Go's cobra (clap subcommands):

   ```text
   baldosa [--config FILE]… serve [APP]… [--http] [--bus]   run apps (all compiled in by default)
   baldosa [--config FILE]… <app> <command>…                 an app's own commands
   ```

   The binary only parses the command line, loads the configuration, sets up logging, handles signals and
   runs apps. **Every app's commands live in that app's crate.** Each app is a Cargo feature of the
   binary (all on by default), so a build can leave apps out.
3. **Every app implements one template, `kit::App`** (crate `kit/`, [kit/docs/app-template.md](../../kit/docs/app-template.md)):
   its name, its config type and compiled-in defaults, `start` (connect, migrate, start-up tasks),
   **`serve`** (HTTP listeners only), **`consume`** (bus subscriptions, schedules and background workers;
   may return at once), and its commands (`migrate` and other management commands at the top level,
   operators' data changes under `admin`). Logging is the process's; apps never install a subscriber.
4. **Roles per process.** `serve` without `--http`/`--bus` runs both roles of every chosen app. The same
   binary can run everything in one process (development), one app per process (production today), or
   HTTP and bus work in separate processes (later: more instances, Kubernetes), with no code change.
5. **One configuration tree, layered.** Lowest to highest: each app's compiled-in `default.toml`, the
   top-level `environment`, each `--config FILE` in order (also `BALDOSA_CONFIG`, paths separated by
   `:`), then environment variables `BALDOSA_<KEY>__<KEY>…` (`BALDOSA_STORE__STRIPE__SECRET_KEY` sets
   `[store.stripe] secret_key`). Each app's section (`[tiles]`, `[store]`…) has exactly the shape of that
   app's `Config`, which the app's crate owns and validates; values two apps share are simply written in
   both. Process-wide keys are top-level: `environment`, `[log]`, `[serve]`. Secrets live in a separate
   file given as a later `--config`. Development uses `config/dev.toml` (committed) and an optional
   `config/secrets.toml` (ignored by Git).
6. **Production keeps one process per app**, as one systemd template unit `baldosa@<app>.service`: OS user,
   database role and database are all named after the app, the binary is `/opt/baldosa/current/baldosa`,
   the configuration is `/etc/baldosa/production.toml` (from `platform/config/production.toml`) plus
   `/etc/baldosa/secrets/<app>.toml` (mode 640, root:`<app>`). Each app keeps its own database: no
   cross-app joins are possible, by design.
7. **Baldosa's code is renamed `tiles`**: `baldosa/` → `tiles/`, crates `baldosa-api` → `tiles`,
   `baldosa-core` → `tiles-core`, config section `[tiles]`, OS user, role and database `tiles`. The
   product and every name other systems or people see stay **Baldosa**: the URL `/baldosa`, the app id
   `baldosa` in identity, the CMS, the store and messaging, permissions `baldosa.*`, bus topics and
   message templates `baldosa.*`, buckets and the CDN host.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep six binaries, share one `CARGO_TARGET_DIR` | Smallest change | Still six command lines, six ways of loading config and logging; no way to split or merge roles |
| One binary, one process for everything in production | One unit, least memory | Loses per-app users, secrets, memory caps and restarts; one crash stops every app |
| **One binary, one process per app in production (chosen)** | One build; same isolation as before; roles and grouping become configuration | Every release ships every app together |
| Keep per-app environment prefixes (`STORE_…`) | No rewrite of the VM's secrets | Two schemes beside the config files; `BALDOSA_` already meant one app |

## Consequences

- One build: a full check compiles shared dependencies once (a few GB instead of about 12).
- A new app is a crate implementing `kit::App` plus one feature and one match arm in `cli/`; its unit is
  `baldosa@<app>`, its secrets `/etc/baldosa/secrets/<app>.toml`.
- Every release ships every app; `platform rollback` rolls back the one binary.
- sqlx's macros need each crate's own dev database: each crate has a `sqlx.toml` naming its variable
  (`TILES_DATABASE_URL`, `STORE_DATABASE_URL`…, set in `.cargo/config.toml`); tests still read
  `DATABASE_URL` and run per crate (`just test`).
- The VM's old units (`identity`, `baldosa-api`, `todos`, `cms`, `store`, `messaging`), `/etc/<app>/env`
  files and `/opt/<app>` directories were replaced in place on 2026-12-18 (`platform migrate-one-binary`,
  a one-off); the `baldosa` role, database and OS user were renamed `tiles`.
