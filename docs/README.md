# Documentation

The documents are the source of truth for *what* each part of `baldosa.app` is and *why* it is built the
way it is. Code comments explain *how*; these documents explain everything else. This page indexes all of
them, wherever they live.

## Index

Each module's documents live in its own `docs/` folder, next to its code, so they move (or go) with it;
its runbooks sit in `<module>/docs/runbooks/`. This folder keeps what belongs to no single module: the
development guide, the ADRs, the decision log, the status, the board, the history and the local-development runbook.

### Platform-wide (this folder)

| Document | What it answers |
|---|---|
| [Status](STATUS.md) | What exists and runs today, on one page |
| [Board](board.md) | Every pending task, with a number: doing, waiting on the owner, next, later |
| [History](history.md) | What was built when, and how it was checked |
| [Development](development.md) | Repo layout, tooling, conventions, how a change is made, local setup |
| [Baldosa logo](baldosa-logo/README.md) | The brand: symbol, name, favicon and app icons, and which one goes where |

### Baldosa, the tile wall (`tiles/docs/`)

| Document | What it answers |
|---|---|
| [Product definition](../tiles/docs/product.md) | What is Baldosa? Who is it for? What is in v1 and what is not? |
| [Architecture](../tiles/docs/architecture.md) | Which components exist and how do they talk to each other? |
| [Grid & rendering](../tiles/docs/grid-and-rendering.md) | Coordinates, wrapping, growing the world, chunks, zoom levels, rendering pipeline |
| [Data model](../tiles/docs/data-model.md) | Database tables and their relationships |
| [Coins & rentals](../tiles/docs/coins-and-rentals.md) | The internal coin, the ledger, vouchers, renting tiles, expiry |
| [API](../tiles/docs/api.md) | HTTP endpoints (draft) |
| [Auth](../tiles/docs/auth.md) | How Baldosa learns who is signed in (gateway headers), roles, suspension |
| [Published content](../tiles/docs/published-content.md) | Process on write, read from the bucket: layout, documents, publisher, unpublishing |
| [Sample tiles](../tiles/docs/samples.md) | The sample wall: what it shows, hanging it in production, taking it away |
| [Limits](../tiles/docs/limits.md) | Every upper cap in one place (generous defaults, config-driven) |
| [Roadmap](../tiles/docs/roadmap.md) | Milestones in build order |

### BUI (`bui/docs/`)

| Document | What it answers |
|---|---|
| [Server-driven UI](../bui/docs/server-driven-ui.md) | The Baldosa UI protocol: components, actions, versioning, native islands |
| [The editor](../bui/docs/editor.md) | The rich-text editor every app can use: tools, blocks of an app's own, autosave, pictures, the stored Markdown |
| [Design system](../bui/docs/design-system.md) | shadcn/ui in `@ehsandar/bui`: brand, tokens, components, Baldosa's chrome |

### The app template (`kit/docs/`)

| Document | What it answers |
|---|---|
| [The app template](../kit/docs/app-template.md) | How every server app is shaped and run by the one binary `baldosa`: `kit::App` (start, serve, consume, commands), the configuration tree, logging, ports and names |

### Identity and the gateway (`identity/docs/`)

| Document | What it answers |
|---|---|
| [Identity & gateway](../identity/docs/identity.md) | The platform identity service, sign-in flows, sessions and tokens, the Caddy gateway, adding an app |

### Store and wallet (`store/docs/`)

| Document | What it answers |
|---|---|
| [Store and wallet](../store/docs/store.md) | *Proposed.* The platform store: plans, products as grants, Stripe, invoices, refunds, grant events to apps; the platform coin wallet |
| [Store ↔ app contract](../store/docs/store-contract.md) | The exact wire contract between the store and a subscribing app; both sides implement and test against it |

### CMS (`cms/docs/`)

| Document | What it answers |
|---|---|
| [CMS (content)](../cms/docs/cms.md) | The content service at `/c`: spaces, pages and blocks, the blog, gateway mounts and `embed`, admin screens |
| [Templates and documents](../cms/docs/content-templates.md) | All content from the CMS (built; §0 lists what differs from the design): templates (fields, validation, view, generated BUI forms), people's documents, mounts, media in the CMS, events to apps; Baldosa ads and task bodies |
| [Shared pages and print layout](../cms/docs/shared-pages-and-print.md) | Restricted pages shared with named people, `cms.page.shared` (built); an A4 print layout (BUI 1.3) and résumé blocks `entry` and `tags` (proposed) |

### Messaging (`messaging/docs/`)

| Document | What it answers |
|---|---|
| [Messaging](../messaging/docs/messaging.md) | *Steps 1–6 built (inbox, email, first messages, campaigns); not switched on in production.* Templated messages to identity user ids over any channel (inbox, email, later SMS, WhatsApp, Telegram, push): connectors, copy from the CMS, consent, the bus flow, campaigns; people created before they sign in |

### Bus (`bus/docs/`)

| Document | What it answers |
|---|---|
| [Bus](../bus/docs/bus.md) | A shared crate: pub/sub, retries, dead letters and one-second schedules in schema `bus` of the one database, with history for debugging; the `bus` app (`bus/server`) serves the admin site's one Bus section and runs the upkeep |

### Stats (`stats/docs/`)

| Document | What it answers |
|---|---|
| [Stats](../stats/docs/stats.md) | What happened in the apps, counted: events from the web in batches, a bus topic per type, what is counted, "How it's going" for admins and a person's own tile |

### Scribe (`scribe/docs/`)

| Doc | Contents |
|---|---|
| [Scribe](../scribe/docs/scribe.md) | What is said near a device as live text and a searchable history: the device's API, recognition in English and Persian, the models, the web. Sessions, their sound if somebody records it, and their events |

### Media (`media/docs/`)

| Document | What it answers |
|---|---|
| [Media pipeline](../media/docs/media-pipeline.md) | Direct uploads to a private bucket, square crops, variants, accent colour: the shared `media` crate, run by the CMS (ADR-0029) |

### Admin site (`admin/docs/`)

| Document | What it answers |
|---|---|
| [Admin site](../admin/docs/admin.md) | One admin site at `/admin/` assembled from each app's section; the admin kit; people and roles |

### Tasks (`todos/docs/`)

| Document | What it answers |
|---|---|
| [Tasks](../todos/docs/todos.md) | The task manager at `/todos`: screens, rules, what it took from the earlier Finexito |

### mosaic, the device (`mosaic/docs/`)

| Document | What it answers |
|---|---|
| [mosaic on the platform](../mosaic/docs/platform.md) | mosaic as a client of the platform: platform apps and modules, the BUI renderer, sign-in, what is built |
| [Pairing](../mosaic/docs/pairing.md) | How a device and a person are paired from both sides, one owner at a time; the device API; threats |
| [Apps](../mosaic/docs/apps.md) | Apps for the device as packages of BUI screens: format, placeholders, permissions and `system.*` actions, the store, installs, updates from the bucket |
| [Firmware](../mosaic/docs/firmware.md) | Versions of the device's own system: the bucket, publishing and withdrawing |
| [Notifications](../mosaic/docs/notifications.md) | Notifications on devices: how they get there, sending one to people or devices, now or later, the device API |
| [Wi-Fi](../mosaic/docs/wifi.md) | A new device without Wi-Fi, choosing a network, the keyboard |
| [Time](../mosaic/docs/time.md) | How the device knows the time, its time zone and summer time |
| [Boot](../mosaic/docs/boot.md) | What the device does at its start, when devices are on, and what an app does when it opens |
| [The SDK](../mosaic/docs/sdk.md) | Writing apps for mosaic: JSON or C, what the system offers to both, Battleship as an example |
| [Baldosa on the device](../mosaic/docs/tiles.md) | The wall of tiles on mosaic, with screenshots: using it, how it loads and draws |
| [Native modules](../mosaic/docs/modules.md) | Apps in C, such as games: events, sensors, files, packaging, crashes |
| [UI kit](../mosaic/docs/ui.md) | The device's design rules and components |
| [System library](../mosaic/docs/system.md) | Storage, sound, clock, Wi-Fi; operating the board from a computer |
| [Hardware](../mosaic/docs/hardware.md) | Pins, I2C addresses, peripherals and dimensions of the board |
| [Device development](../mosaic/docs/development.md) | ESP-IDF setup, flashing, troubleshooting |

### Infrastructure (`platform/docs/`)

| Document | What it answers |
|---|---|
| [Infrastructure](../platform/docs/infrastructure.md) | Hetzner, Cloudflare, DNS, TLS, deployment, backups, secrets |

## Architecture Decision Records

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
| [0011](adr/0011-bucket-first-public-reads.md) | Process on write, read from the bucket | Accepted; the outbox amended by 0041 |
| [0012](adr/0012-direct-private-uploads-and-async-processing.md) | Direct uploads to a private bucket, server-side processing, square images | Accepted |
| [0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md) | Ledger invariants enforced by Postgres, and idempotent UI actions | Accepted; Baldosa's ledger superseded by 0028 |
| [0014](adr/0014-wireguard-vpn-on-the-vm.md) | Personal WireGuard VPN on the production VM | Accepted |
| [0015](adr/0015-shadcn-design-language-lit-component-library.md) | shadcn/ui design language, as an in-repo Lit component library | Superseded by 0020 |
| [0016](adr/0016-platform-identity-service-and-gateway.md) | A platform identity service and an authenticating gateway | Accepted |
| [0017](adr/0017-single-origin-path-routing.md) | One origin, apps on paths, through one Caddy gateway | Accepted; hosting superseded by 0019 |
| [0018](adr/0018-shared-host-postgresql.md) | One PostgreSQL on the host for every app | Accepted; container access superseded by 0019, a database per app by 0034 |
| [0019](adr/0019-native-processes-one-caddy-monorepo.md) | Native processes behind one Caddy, containers only for Python, one repository | Accepted |
| [0020](adr/0020-shared-bui-react-shadcn-static-web.md) | One shared BUI for every app: the protocol crate and a React + shadcn/ui library, static builds only | Accepted |
| [0021](adr/0021-cms-content-service-mounts-and-embeds.md) | A content service (CMS) whose pages other apps mount and embed | Accepted |
| [0022](adr/0022-platform-roles.md) | Platform roles: admin access is a grant on the one platform user | Partly superseded by 0023 |
| [0023](adr/0023-permissions-per-action.md) | Every action needs a permission; roles are sets of permissions | Accepted |
| [0024](adr/0024-admin-site-assembled-from-app-sections.md) | One admin site, assembled from a section each app declares | Accepted |
| [0025](adr/0025-store-service-and-grant-events.md) | A platform store that sells grants and tells apps through events | Proposed |
| [0026](adr/0026-platform-wallet.md) | One platform coin wallet, next to the store | Accepted; completed by 0028 |
| [0027](adr/0027-postgres-bus.md) | A shared bus crate on each app's PostgreSQL: pub/sub, retries, schedules | Accepted; one shared bus since 0034 |
| [0028](adr/0028-baldosa-local-ledger-retired.md) | Baldosa's own coin ledger and vouchers are retired | Accepted |
| [0029](adr/0029-cms-templates-and-documents.md) | Content is CMS documents made from templates; apps show it, never serve it | Accepted |
| [0030](adr/0030-messaging-service.md) | A platform messaging service: templated messages to user ids, through swappable connectors | Accepted |
| [0031](adr/0031-people-before-sign-in.md) | People can exist in identity before they first sign in | Accepted |
| [0032](adr/0032-dev-databases-on-the-vm.md) | Development databases live on the VM's PostgreSQL, over the VPN | Superseded by 0036 (the owner login, credentials and CI parts still hold) |
| [0033](adr/0033-one-binary.md) | One binary, `baldosa`, runs every app; Baldosa's code becomes `tiles` | Accepted; databases superseded by 0034, naming by 0038, one process per app by 0040 |
| [0034](adr/0034-one-database-schema-per-app.md) | One database, `baldosa`, with a schema per app, and one bus | Accepted; steps 1–4 built |
| [0035](adr/0035-shared-pages-and-print-layout.md) | CMS pages shared with named people, and a print layout (BUI 1.3) | Accepted; built |
| [0036](adr/0036-local-dev-database-in-docker.md) | The development database runs locally in Docker | Accepted |
| [0037](adr/0037-no-app-users-tables.md) | Apps keep no users tables: the caller from the gateway, others from a people cache | Accepted |
| [0038](adr/0038-code-names-apart-from-product-labels.md) | Code names are fixed and apart from product labels: `tiles`, `todos`; `baldosa` is the platform | Accepted |
| [0039](adr/0039-platform-buckets-with-a-folder-per-app.md) | The R2 buckets are the platform's, with a folder per app | Accepted |
| [0040](adr/0040-one-process-in-production.md) | Production runs every app in one process, `baldosa.service` (one OS user, a peer map to each app's role) | Accepted; amends 0033 and 0019 |
| [0041](adr/0041-every-queue-is-the-bus.md) | All background work is the bus: no queues, loops or sweeps of an app's own; "latest wins" messages | Accepted; amends 0011 and 0029 |
| [0042](adr/0042-web-tokens-in-local-storage.md) | Zero cookies: the web signs in like a native app, its tokens in localStorage | Accepted; amends 0016 |
| [0043](adr/0043-one-platform-name.md) | People have one name, the platform's | Accepted; amends 0037 |
| [0044](adr/0044-http-to-ask-bus-to-tell.md) | Between apps: HTTP to ask, the bus for everything that can wait | Accepted |
| [0045](adr/0045-mosaic-shared-ui-kit-and-system-library.md) | mosaic: all device apps on a shared UI kit and system library | Accepted |
| [0046](adr/0046-mosaic-apps-as-modules-in-a-system-firmware.md) | mosaic: apps are modules inside a system firmware | Accepted; its store replaced by 0050 |
| [0047](adr/0047-mosaic-lives-in-this-repository.md) | mosaic, the device, lives in this repository as a client of the platform | Accepted |
| [0048](adr/0048-bui-on-the-device.md) | mosaic renders BUI natively, as a BUI 1.0 client in the system firmware | Accepted |
| [0049](adr/0049-device-sign-in.md) | Devices are paired from both sides, belong to one person, and get their tokens through mosaic | Accepted |
| [0050](adr/0050-mosaic-apps-are-bui-packages.md) | mosaic's apps are packages of BUI screens, and the system is reached through `system.*` actions | Accepted; amends 0046 |
| [0051](adr/0051-mosaic-firmware-updates.md) | mosaic updates its own firmware from the bucket: signed, with rollback, released by `just release` | Accepted; the device's base, the server and the release step are built; amended by 0052 |
| [0052](adr/0052-releases-on-github-from-a-tag.md) | Releases run on GitHub Actions, from a `v*` tag, firmware included | Accepted; amends 0051 |
| [0053](adr/0053-notifications-on-the-device.md) | Notifications reach mosaic by polling, wait on the server and belong to an app; people through messaging's channel `device` | Accepted |
| [0054](adr/0054-named-actions-and-buttons-in-packages.md) | mosaic's packages get named actions and the buttons on the case; Pomodoro becomes a package | Accepted; amends 0046 and 0050 |
| [0055](adr/0055-boot-sequences.md) | The device's boot sequence is code in the firmware, with automatic firmware updates; every app has a `boot` of its own in its package | Accepted |
| [0056](adr/0056-apps-with-logic-are-written-in-c.md) | On mosaic, logic and games are written in C, with events, sensors and files; JSON draws screens | Accepted; amends 0050 and 0054; partly built |
| [0057](adr/0057-wifi-is-set-up-on-the-device.md) | Wi-Fi is set up on the device itself, with a keyboard on its screen | Accepted |
| [0058](adr/0058-the-clock-sets-itself.md) | mosaic's clock sets itself, with the platform's time and the country of the request | Accepted |
| [0059](adr/0059-devices-in-other-apps.md) | mosaic's devices reach other apps with their own token, for the few calls an app has for devices; Tasks is the first | Accepted; amends 0049 |
| [0060](adr/0060-mosaic-app-versions-published-by-an-admin.md) | mosaic's store has JSON and C apps, releases upload versions, an admin publishes them, and a device's own changes win | Accepted; amends 0050 and 0056; built |
| [0061](adr/0061-modules-read-the-public-bucket.md) | mosaic's apps in C read the public bucket through the system, which decodes WebP; the wall of tiles is the first | Accepted; builds on 0011 and 0056 |
| [0062](adr/0062-one-editor-in-bui.md) | One rich-text editor in BUI for every app, configured by the server, with Markdown as the stored format | Accepted |
| [0063](adr/0063-the-first-tile-starts-on-the-device.md) | The first tile starts on the device: a picture is chosen, framed and seen in its place before anyone signs in; the draft stays in the browser until then | Accepted |
| [0064](adr/0064-stats-count-from-the-bus.md) | Stats is an app that counts from the bus: the web sends events in batches, each becomes a message under the topic of its type; counts only, nobody's trail | Accepted |
| [0065](adr/0065-any-number-of-days-and-taking-a-tile-down.md) | A tile is lit for any number of days, and its renter can take it down; no coins come back | Accepted |
| [0066](adr/0066-coins-inside-an-app-and-asking-for-them.md) | The store answers the coins screens inside Baldosa; people can ask for coins, a person answers; messages to a role | Accepted |
| [0067](adr/0067-write-to-us-and-messages-to-an-address.md) | "Write to us" is one form of messaging's inside every app, also for visitors; a message may go to an address | Accepted |
| [0068](adr/0068-anyone-can-report-and-owners-are-told-why.md) | Anyone can report a picture; an owner is told why theirs was taken down, and its days wait | Accepted |
| [0069](adr/0069-sign-in-by-email.md) | Sign-in with a link or a code by email, in the browser that asked for it; the admin site stays with Google | Accepted |
| [0070](adr/0070-deleting-an-account.md) | People change their name and delete their account themselves; every app forgets them from one event; the ledger stays | Accepted |
| [0071](adr/0071-link-previews-from-the-server.md) | A link to a tile shows its picture in messages: the gateway sends preview programs to a head-only page | Accepted |
| [0072](adr/0072-admin-screens-lead-to-other-apps.md) | An admin screen can show and lead to another app's: `/admin/~<app>/…`, asked of that app with its own permissions; "Today" is made of them | Accepted |
| [0073](adr/0073-scribe-keeps-text-never-sound.md) | Scribe: a device listens, TinyASR in our own process writes down what is said, and the sound is only ever in memory | Accepted; amended by 0074 |
| [0074](adr/0074-sessions-and-the-sound-if-wanted.md) | Scribe keeps sessions from start to stop, and the sound of those that somebody records, in the private bucket; the bus hears when one ends | Accepted; amends 0073 |

Template: [adr/template.md](adr/template.md). Small, easily reversed decisions are logged in the
[decision log](decision-log.md).

## Runbooks (procedures)

Step-by-step procedures for operating the service.

| Runbook | When to use it |
|---|---|
| [Local development](runbooks/local-development.md) | Setting up a machine to work on Baldosa |
| [First-time server setup](../platform/docs/runbooks/server-setup.md) | Provisioning the Hetzner VM and Cloudflare from scratch |
| [Deploy](../platform/docs/runbooks/deploy.md) | Shipping a new version |
| [Backup & restore](../platform/docs/runbooks/backup-restore.md) | Nightly backups; restoring after data loss |
| [Platform](../platform/docs/runbooks/platform.md) | Moving the VM to the platform layout; adding an app; identity operations |
| [Code names](../platform/docs/runbooks/code-names.md) | One-off: production's `finexito` role, schema, OS user, secrets and site become `todos` (ADR-0038) |
| [One process](../platform/docs/runbooks/one-process.md) | One-off: production's `baldosa@<app>` units become one `baldosa.service` (ADR-0040), and its rollback |
| [Moving to `baldosa.app`](../platform/docs/runbooks/baldosa-app.md) | One-off: the platform leaves `ehsandar.dev` for `baldosa.app` |
| [mosaic goes live](../platform/docs/runbooks/mosaic.md) | One-off: releasing mosaic's backend and website and pairing the first device |
| [mosaic's app store goes live](../platform/docs/runbooks/mosaic-apps.md) | One-off: the bucket for mosaic's apps, and the first firmware that uses it |
| [Admin operations](../tiles/docs/runbooks/admin-operations.md) | The admin site; granting coins, issuing vouchers, growing the world, hiding a tile |
| [Personal VPN](../platform/vpn/README.md) | Setting up `vpn.ehsandar.dev` (WireGuard) and adding devices |

## Conventions for these documents

- Diagrams are written in [Mermaid](https://mermaid.js.org/) so they live next to the text and render on GitHub.
- British English.
- Each document starts with a one-paragraph summary, so you can stop reading early.
- Anything undecided is listed under **Open questions** at the end of the relevant document.
