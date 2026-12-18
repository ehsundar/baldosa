# Baldosa

> *baldosa* (Spanish): a floor tile.

Baldosa is a small, invite-friendly **tile wall**: a two-dimensional grid of square tiles
("baldosas") where each tile can be rented with an internal coin and filled with a picture,
a short description, a link and contact details. Visitors pan and zoom around the wall; from
far away they see a mosaic of accent colours, and up close they see the real pictures and can
open any tile to read more.

It is a hobby project for the author, friends, colleagues and family — not a commercial
advertising platform (yet).

- **Live:** https://ehsandar.dev/baldosa/
- **Status:** design phase — documentation only, no code yet.

```
        x →
  y   ┌────┬────┬────┬────┬────┐
  ↓   │ 🟦 │ 🟨 │    │ 🟥 │    │      zoomed out: accent colours
      ├────┼────┼────┼────┼────┤      zoomed in:  real pictures
      │    │ 🟩 │(0,0)│   │ 🟪 │      tap a tile: details + contact
      ├────┼────┼────┼────┼────┤
      │ 🟧 │    │ 🟫 │    │ 🟦 │      edges wrap around (torus)
      └────┴────┴────┴────┴────┘
```

## Key ideas

| Idea | Summary | Read more |
|---|---|---|
| Finite world that wraps | A rectangle of tiles around `(0, 0)`; walking off one edge brings you back on the other. The admin grows each edge independently. | [Grid & rendering](tiles/docs/grid-and-rendering.md) |
| Level of detail | Far away → one colour per tile; closer → thumbnails; closest → full pictures. | [Grid & rendering](tiles/docs/grid-and-rendering.md) |
| Coins, not money | A closed-loop internal coin, gifted by the admin or via voucher codes. No real payments in v1. | [Coins & rentals](tiles/docs/coins-and-rentals.md) |
| Rent a tile | Spend coins to rent a tile for a period; put up a picture, text, link and contact. | [Coins & rentals](tiles/docs/coins-and-rentals.md) |
| Native clients | Web (TypeScript + WebGL2; React + shadcn/ui from the shared BUI package, static builds only) and iOS (Swift + SwiftUI + Metal). | [ADR-0007](docs/adr/0007-native-clients.md), [ADR-0020](docs/adr/0020-shared-bui-react-shadcn-static-web.md) |
| Server-driven UI | Every screen around the grid is described by the server (our own *Baldosa UI* protocol) and rendered natively by each client. | [Server-driven UI](bui/docs/server-driven-ui.md) |
| Rust backend | `axum` + PostgreSQL on a Hetzner VM, behind Cloudflare. | [Architecture](tiles/docs/architecture.md) |
| Process on write, read from the bucket | Images, accent colours, chunks and tile details are computed once when they change and published to R2; browsing never hits the server. | [Published content](tiles/docs/published-content.md) |
| Google login | Sign in with Google on both platforms; the server issues its own sessions. | [Auth](tiles/docs/auth.md) |

## Tech stack (proposed)

| Layer | Choice |
|---|---|
| Server | Rust, `axum`, `tokio`, `sqlx` (plain SQL, no ORM), `utoipa` (OpenAPI), `schemars` (BUI schema), `tracing` |
| Database | PostgreSQL 17 |
| Object storage | Cloudflare R2 (free tier) at `baldosa-cdn.ehsandar.dev`: images and published JSON documents |
| Web client | TypeScript, Vite, hand-written WebGL2 grid renderer; screens drawn by `@ehsandar/bui` (React, shadcn/ui) |
| iOS client | Swift 6, SwiftUI (iOS 17+), Metal grid renderer |
| UI delivery | Baldosa UI (BUI): server-driven JSON screens rendered natively; grid and platform features as native islands |
| Hosting | Hetzner Cloud VM (native Caddy, one binary run as a systemd unit per app, host PostgreSQL), Cloudflare Tunnel, Cloudflare CDN cache, R2 |
| Auth | Google ID tokens verified by the server → server-side sessions |

## Repository layout

One repository for everything served on `ehsandar.dev` ([ADR-0019](docs/adr/0019-native-processes-one-caddy-monorepo.md)):

```
./
├── README.md              ← you are here
├── docs/                  ← the index of every doc, ADRs, decision log, development guide (shared)
├── cli/  kit/            ← the one binary `baldosa` that runs every app, and the app template (kit/docs/app-template.md)
├── config/                ← development configuration (dev.toml) and your local secrets
├── tiles/                 ← Baldosa's code
│   ├── core/  server/     ← Rust: domain logic; the app (API, screens, migrations)
│   ├── clients/web/       ← TypeScript + WebGL2 wall, React + @ehsandar/bui around it
│   ├── clients/ios/       ← Swift + SwiftUI + Metal
│   ├── contracts/         ← generated API / BUI contracts and test vectors
│   └── infra/             ← local dev stack (Postgres, MinIO, gateway), R2 bucket rules
├── bui/                   ← BUI, shared by every app: protocol crate, contracts, React + shadcn/ui package
├── finexito/              ← the task manager: server (Rust) and web app (on @ehsandar/bui)
├── cms/                   ← content: pages, blog, what apps mount at /pages/ and embed (Rust + @ehsandar/bui)
├── store/                 ← the store and the platform coin wallet: server (Rust) and web app (on @ehsandar/bui)
├── identity/              ← platform sign-in service (Rust)
├── platform/              ← the VM: Caddy gateway, tunnel, systemd units, PostgreSQL, backups, VPN, deploy
│
│   every module keeps its own design docs in <module>/docs/ (runbooks in <module>/docs/runbooks/)
├── landing/               ← the personal landing page
└── .github/workflows/     ← CI / CD
```

## Documentation

Start at the [documentation index](docs/README.md). Suggested reading order:

1. [Product definition](tiles/docs/product.md) — what Baldosa is and what v1 includes
2. [Architecture](tiles/docs/architecture.md) — the big picture
3. [Grid & rendering](tiles/docs/grid-and-rendering.md) — the heart of the project
4. [Server-driven UI](bui/docs/server-driven-ui.md) — how screens reach every native client
5. [Published content](tiles/docs/published-content.md) — why reads come from the bucket
6. [Roadmap](tiles/docs/roadmap.md) — what gets built in which order

## Licence

Private hobby project. Licence to be decided.
