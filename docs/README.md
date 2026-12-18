# Baldosa documentation

This folder is the source of truth for *what* Baldosa is and *why* it is built the way it is.
Code comments explain *how*; these documents explain everything else.

## Index

| # | Document | What it answers |
|---|---|---|
| 01 | [Product definition](01-product.md) | What is Baldosa? Who is it for? What is in v1 and what is not? |
| 02 | [Architecture](02-architecture.md) | Which components exist and how do they talk to each other? |
| 03 | [Grid & rendering](03-grid-and-rendering.md) | Coordinates, wrapping, growing the world, chunks, zoom levels, rendering pipeline |
| 04 | [Data model](04-data-model.md) | Database tables and their relationships |
| 05 | [Coins & rentals](05-coins-and-rentals.md) | The internal coin, the ledger, vouchers, renting tiles, expiry |
| 06 | [API](06-api.md) | HTTP endpoints (draft) |
| 07 | [Auth](07-auth.md) | How Baldosa learns who is signed in (gateway headers), roles, suspension |
| 08 | [Media pipeline](08-media-pipeline.md) | Direct uploads to a private bucket, square crops, variants, accent colour: the shared `media` crate, run by the CMS (ADR-0029) |
| 09 | [Infrastructure](09-infrastructure.md) | Hetzner, Cloudflare, DNS, TLS, deployment, backups, secrets |
| 10 | [Development](10-development.md) | Repo layout, tooling, conventions, local setup |
| 11 | [Roadmap](11-roadmap.md) | Milestones in build order |
| 12 | [Server-driven UI](12-server-driven-ui.md) | The Baldosa UI protocol: components, actions, versioning, native islands |
| 13 | [Published content](13-published-content.md) | Process on write, read from the bucket: layout, documents, publisher, unpublishing |
| 14 | [Limits](14-limits.md) | Every upper cap in one place (generous defaults, config-driven) |
| 15 | [Design system](15-design-system.md) | shadcn/ui in `@ehsandar/bui`: brand, tokens, components, Baldosa's chrome |
| 16 | [Identity & gateway](16-identity.md) | The platform identity service, sign-in flows, sessions and tokens, the Caddy gateway, adding an app |
| 17 | [Finexito](17-finexito.md) | The task manager at `/finexito`: screens, rules, what it took from the earlier Finexito |
| 18 | [CMS (content)](18-cms.md) | The content service at `/c`: spaces, pages and blocks, the blog, gateway mounts and `embed`, admin screens |
| 19 | [Admin site](19-admin.md) | One admin site at `/admin/` assembled from each app's section; the admin kit; people and roles |
| 20 | [Store and wallet](20-store.md) | *Proposed.* The platform store: plans, products as grants, Stripe, invoices, refunds, grant events to apps; the platform coin wallet |
| 21 | [Bus](21-bus.md) | A shared crate: pub/sub, retries, dead letters and one-second schedules in each app's PostgreSQL, with history for debugging |
| 22 | [Templates and documents](22-content-templates.md) | All content from the CMS (built; §0 lists what differs from the design): templates (fields, validation, view, generated BUI forms), people's documents, mounts, media in the CMS, events to apps; Baldosa ads and Finexito task bodies |
| 23 | [Messaging](23-messaging.md) | *Steps 1–6 built (inbox, email, first messages, campaigns); not switched on in production.* Templated messages to identity user ids over any channel (inbox, email, later SMS, WhatsApp, Telegram, push): connectors, copy from the CMS, consent, the bus flow, campaigns; people created before they sign in |
| 24 | [The app template](24-apps.md) | How every server app is shaped and run by the one binary `baldosa`: `kit::App` (start, serve, consume, commands), the configuration tree, logging, ports and names |

### Architecture Decision Records

Short documents that capture a single decision, its context and its trade-offs.
New decisions get a new number; superseded ones are marked, never deleted.

| ADR | Title | Status |
|---|---|---|
| [0001](adr/0001-record-architecture-decisions.md) | Record architecture decisions | Accepted |
| [0002](adr/0002-rust-axum-postgres.md) | Rust + axum + PostgreSQL for the server | Accepted |
| [0003](adr/0003-frontend-expo-skia.md) | Expo + React Native + Skia for web and iOS | Superseded by 0007 |
| [0004](adr/0004-closed-loop-coins.md) | Closed-loop internal coins instead of real payments | Accepted |
| [0005](adr/0005-wrapping-rectangular-world.md) | A wrapping rectangular world grown edge by edge | Accepted |
| [0006](adr/0006-cloudflare-tunnel-and-flat-subdomains.md) | Cloudflare Tunnel and flat subdomains | Tunnel accepted; subdomains superseded by 0017 |
| [0007](adr/0007-native-clients.md) | Fully native client per platform | Accepted; web UI toolkit superseded by 0020 |
| [0008](adr/0008-own-sdui-protocol.md) | Our own server-driven UI protocol (Baldosa UI) | Accepted |
| [0009](adr/0009-sql-first-no-orm.md) | SQL first: no ORM, no query builder | Accepted |
| [0010](adr/0010-future-monetisation-options.md) | Future monetisation options (coin packages, Telegram Stars) | Deferred |
| [0011](adr/0011-bucket-first-public-reads.md) | Process on write, read from the bucket | Accepted |
| [0012](adr/0012-direct-private-uploads-and-async-processing.md) | Direct uploads to a private bucket, server-side processing, square images | Accepted |
| [0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md) | Ledger invariants enforced by Postgres, and idempotent UI actions | Accepted; Baldosa's ledger superseded by 0028 |
| [0014](adr/0014-wireguard-vpn-on-the-vm.md) | Personal WireGuard VPN on the production VM | Accepted |
| [0015](adr/0015-shadcn-design-language-lit-component-library.md) | shadcn/ui design language, as an in-repo Lit component library | Superseded by 0020 |
| [0016](adr/0016-platform-identity-service-and-gateway.md) | A platform identity service and an authenticating gateway | Accepted |
| [0017](adr/0017-single-origin-path-routing.md) | One origin, apps on paths, through one Caddy gateway | Accepted; hosting superseded by 0019 |
| [0018](adr/0018-shared-host-postgresql.md) | One PostgreSQL on the host for every app | Accepted; container access superseded by 0019 |
| [0019](adr/0019-native-processes-one-caddy-monorepo.md) | Native processes behind one Caddy, containers only for Python, one repository | Accepted |
| [0020](adr/0020-shared-bui-react-shadcn-static-web.md) | One shared BUI for every app: the protocol crate and a React + shadcn/ui library, static builds only | Accepted |
| [0021](adr/0021-cms-content-service-mounts-and-embeds.md) | A content service (CMS) whose pages other apps mount and embed | Accepted |
| [0022](adr/0022-platform-roles.md) | Platform roles: admin access is a grant on the one platform user | Partly superseded by 0023 |
| [0023](adr/0023-permissions-per-action.md) | Every action needs a permission; roles are sets of permissions | Accepted |
| [0024](adr/0024-admin-site-assembled-from-app-sections.md) | One admin site, assembled from a section each app declares | Accepted |
| [0025](adr/0025-store-service-and-grant-events.md) | A platform store that sells grants and tells apps through events | Proposed |
| [0026](adr/0026-platform-wallet.md) | One platform coin wallet, next to the store | Accepted; completed by 0028 |
| [0027](adr/0027-postgres-bus.md) | A shared bus crate on each app's PostgreSQL: pub/sub, retries, schedules | Accepted |
| [0028](adr/0028-baldosa-local-ledger-retired.md) | Baldosa's own coin ledger and vouchers are retired | Accepted |
| [0029](adr/0029-cms-templates-and-documents.md) | Content is CMS documents made from templates; apps show it, never serve it | Accepted |
| [0030](adr/0030-messaging-service.md) | A platform messaging service: templated messages to user ids, through swappable connectors | Accepted |
| [0031](adr/0031-people-before-sign-in.md) | People can exist in identity before they first sign in | Accepted |
| [0032](adr/0032-dev-databases-on-the-vm.md) | Development databases live on the VM's PostgreSQL, over the VPN | Accepted |
| [0033](adr/0033-one-binary.md) | One binary, `baldosa`, runs every app; Baldosa's code becomes `tiles` | Accepted |

Template: [adr/template.md](adr/template.md). Small, easily reversed decisions are logged in the
[decision log](decision-log.md); build progress is in [STATUS.md](STATUS.md).

### Runbooks (procedures)

Step-by-step procedures for operating the service.

| Runbook | When to use it |
|---|---|
| [Local development](runbooks/local-development.md) | Setting up a machine to work on Baldosa |
| [First-time server setup](runbooks/server-setup.md) | Provisioning the Hetzner VM and Cloudflare from scratch |
| [Deploy](runbooks/deploy.md) | Shipping a new version |
| [Backup & restore](runbooks/backup-restore.md) | Nightly backups; restoring after data loss |
| [Platform](runbooks/platform.md) | Moving the VM to the platform layout; adding an app; identity operations |
| [Admin operations](runbooks/admin-operations.md) | The admin site; granting coins, issuing vouchers, growing the world, hiding a tile |
| [Personal VPN](../platform/vpn/README.md) | Setting up `vpn.ehsandar.dev` (WireGuard) and adding devices |

## Conventions for these documents

- Diagrams are written in [Mermaid](https://mermaid.js.org/) so they live next to the text and render on GitHub.
- British English.
- Each document starts with a one-paragraph summary, so you can stop reading early.
- Anything undecided is listed under **Open questions** at the end of the relevant document.
