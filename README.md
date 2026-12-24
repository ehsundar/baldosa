<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/baldosa-logo/logo/logo-on-dark.svg">
  <img src="docs/baldosa-logo/logo/logo-on-light.svg" alt="Baldosa" height="64">
</picture>

# baldosa.app

One repository for everything served on [baldosa.app](https://baldosa.app): a small platform of
self-hosted apps, and the apps on it. The repository and its binary are called **Baldosa**, after the
first app, a wall of rentable tiles.

## Goals

- **Build and drop apps fast.** A new app is a crate on a shared template, gets sign-in, permissions,
  content, payments, messaging and an admin section from the platform, and ships without a client release.
- **Keep it cheap and simple to run.** One VM, one binary, one database, one gateway; no containers for our
  own code, no server rendering, no ORM.
- **Apps stay decoupled.** Each owns its schema and talks to the others only through events on a shared bus.

## What is in place

| Piece | What it does | Docs |
|---|---|---|
| **One binary** (`cli/`, `kit/`) | `baldosa` runs every app: `baldosa serve [app…]`, `baldosa <app> <command>`. Every app implements `kit::App`; one config tree, `[<app>]` per app. | [App template](kit/docs/app-template.md), [ADR-0033](docs/adr/0033-one-binary.md) |
| **One database** | PostgreSQL 17, a schema per app, owned by that app's role. No cross-schema reads without an approved grant. | [ADR-0034](docs/adr/0034-one-database-schema-per-app.md) |
| **Bus** (`bus/`) | Pub/sub, retries, dead letters and schedules in Postgres. Topics are `<app>.<event>`. | [Bus](bus/docs/bus.md) |
| **Identity & gateway** (`identity/`) | Platform sign-in; Caddy authenticates each request and passes the caller and their permissions to apps. Every action needs a permission; roles are sets of them. | [Identity](identity/docs/identity.md), [ADR-0023](docs/adr/0023-permissions-per-action.md) |
| **BUI** (`bui/`) | Our server-driven UI: the server sends screens as data, clients (React + shadcn/ui, SwiftUI) render them. | [Server-driven UI](bui/docs/server-driven-ui.md) |
| **CMS** (`cms/`) | Pages, blog and templated documents that apps mount at `/<app>/pages/` or embed in screens. | [CMS](cms/docs/cms.md) |
| **Media** (`media/`) | Direct uploads to a private bucket, square crops, published variants. | [Media pipeline](media/docs/media-pipeline.md) |
| **Store & wallet** (`store/`) | Products sold as grants to apps, Stripe, invoices; the platform coin ledger. *Live, with payments in money off until Stripe is set up.* | [Store](store/docs/store.md) |
| **Messaging** (`messaging/`) | Templated messages to people over inbox, email and mosaic devices. | [Messaging](messaging/docs/messaging.md) |
| **Admin site** (`admin/`) | One admin at `/admin/`, assembled from a section each app declares. | [Admin](admin/docs/admin.md) |
| **Platform** (`platform/`) | Hetzner VM → Cloudflare Tunnel → one Caddy; every app in one `baldosa.service` process; static web builds; nightly backups to R2; releases on GitHub from a `v*` tag. | [Infrastructure](platform/docs/infrastructure.md) |

### Apps

- **Baldosa** (`tiles/`) — a wrapping, zoomable wall of square tiles people rent with coins. Hand-written
  WebGL2 on the web, Metal on iOS. [Product](tiles/docs/product.md)
- **Tasks** (`todos/`) — a task manager. [Tasks](todos/docs/todos.md)
- **Landing page** (`landing/`) — the site's front page.
- **mosaic** (`mosaic/`) — the platform on a device: a small operating system for an ESP32-S3 touchscreen box.
  [mosaic](mosaic/README.md)

## Stack

Rust (`axum`, `tokio`, `sqlx` with hand-written SQL) · PostgreSQL 17 · React + Vite + Tailwind v4 +
shadcn/ui, static builds only · Swift 6 + SwiftUI · Cloudflare (tunnel, CDN, R2) · Hetzner.

## Getting started

```bash
just setup   # install, start Postgres + MinIO + gateway, migrate, seed the CMS
just dev     # run every app; open http://localhost:8000/<app>/
```

Then `just check` and `just test`. More in [local development](docs/runbooks/local-development.md) and
the [development guide](docs/development.md).

## Documentation

The docs are the source of truth. Start at the [index](docs/README.md); each module keeps its own docs in
`<module>/docs/`. Decisions are in [ADRs](docs/adr/) and the [decision log](docs/decision-log.md); what is
built and deployed is in [STATUS](docs/STATUS.md).

## Licence

Private hobby project. Licence to be decided, except `mosaic/`, which is [GPL-3.0](mosaic/LICENSE).
