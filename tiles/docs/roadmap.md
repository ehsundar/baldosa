# Roadmap

**Summary.** Build the risky, fun part first (the grid on web), then the server-driven UI foundation,
then accounts, coins and rentals — all delivered through BUI screens. The native iOS client follows and
gets every non-grid screen for free by implementing the BUI renderer. Each milestone ends with something
usable and deployed.

---

```mermaid
gantt
    dateFormat  YYYY-MM-DD
    axisFormat  %b
    title Baldosa milestones (indicative, hobby pace)
    section Foundations
    M0 Docs, repo, CI, skeletons         :m0, 2026-12-01, 14d
    section Core (web first)
    M1 Read-only wall + deploy           :m1, after m0, 28d
    M2 BUI core + tile screen + sign-in  :m2, after m1, 21d
    M3 Coins, vouchers, admin            :m3, after m2, 21d
    M4 Rentals, listings, uploads        :m4, after m3, 28d
    section Native iOS
    M5 iOS: Metal grid + BUI renderer    :m5, after m4, 35d
    section Later
    M6 Polish & scale                    :m6, after m5, 28d
```

## M0 · Foundations

- [x] Product definition, architecture, ADRs, runbooks
- [x] Decide client strategy (native per platform) and SDUI approach (own protocol, BUI)
- [x] GitHub Actions: `fmt` / `clippy` / `sqlx check` / `tsc` / lint (`.github/workflows/server.yml`, `web.yml`)
- [ ] Git remote and `main` branch protection — *needs a human (GitHub account); see [STATUS](../../docs/STATUS.md)*
- [x] `tiles/server/` workspace skeleton: `tiles-core`, `baldosa-ui`, `baldosa-api` with `/healthz`, config, tracing, Postgres, first migration
- [x] `tiles/contracts/` generation and CI diff check
- [x] `tiles/clients/web` skeleton: Vite + Lit + a WebGL2 canvas drawing a test pattern
- [x] `tiles/infra/docker-compose.dev.yml`, `justfile`
- [x] `[limits]` config section and `/v1/config` limits ([Limits](limits.md))
- [x] Answer the open questions in [Product §8](product.md#8-open-questions)

**Done when:** `just dev` runs API + web locally and CI is green.

## M1 · Read-only wall (web) + first deploy

- [x] `tiles-core::grid` + `grid_vectors.json`; TS implementation passing the same vectors
- [x] `world`, `chunks`, `listings`, `images` tables; seed script
- [x] Publisher + `publish_jobs` outbox; `world.json` and chunk documents in `baldosa-public`; `baldosa tiles admin publish --all`
- [x] WebGL2 renderer: camera, pan/pinch/wheel, inertia, zoom limits, wrapping, LOD L0–L3, texture atlases
- [x] Deep links `/@x,y`
- [x] Production compose, Cloudflare Tunnel config, web image, deploy workflow
- [x] Hetzner VM + Cloudflare Tunnel + R2 provisioned ([server setup](../../platform/docs/runbooks/server-setup.md)) — live since 2026-12-04
- [x] Backup container (nightly `pg_dump`, retention) and **one restore rehearsed locally** against MinIO
- [ ] Nightly backups running against R2 — *needs a human (R2 bucket + token)*

**Done when:** `https://ehsandar.dev/baldosa/` shows seeded tiles at 60 fps on the author's phone and laptop.

## M2 · Server-driven UI core + sign-in

- [x] `baldosa-ui` crate: BUI 1.0 core components, actions, `ActionResult`, capabilities, schema export, fixtures
- [x] `/v1/ui/screens/*`, `/v1/ui/actions/*`, `/v1/ui/theme`
- [x] Web BUI renderer (Lit) + conformance tests + `/dev/gallery`
- [x] Web shell: side panel ≥ 900 px, bottom sheet below; History API routes
- [x] Tile detail: pre-built public BUI screen published to the bucket + `/tile/{x}/{y}/actions` from the API
- [x] Google sign-in (`sign_in` island), sessions, `/me` screen, admin role via `auth.admin_emails`

## M3 · Coins

- [x] Ledger tables, constraints, balance invariant check
- [x] Actions: `voucher.redeem`, `admin.grant`, `admin.voucher.*`; welcome bonus (config, off by default)
- [x] Screens: `/wallet`, `/admin/users`, `/admin/vouchers`, `/admin/audit`
- [x] Admin CLI subcommands
- [x] Idempotent UI actions (stored results per `Idempotency-Key`); `pricing` in `/v1/config`

**Done when:** the author can hand out a voucher code and friends see coins in their wallet.

## M4 · Rentals & listings

- [x] Rent / renew actions; overlap constraint; grace window; sweeper; reports and moderation; seed pays real rentals
- [x] Media: private bucket + presigned uploads, square crop UI (web), image worker → public variants + accent colour; ordered images (first = tile); re-crop; unpublish on moderation; `image_upload`, `colour_picker`, `tile_preview` islands (web)
- [x] Screens: `/rent/{x}/{y}`, `/listing/edit`, `/report/{id}`, `/me/tiles`, `/admin/reports`, `/admin/world` (server)
- [x] Invalidation keys wired from actions to grid chunks (server: `invalidate` + `published` on every rental, listing and moderation action)

- [x] Ads are CMS documents (ADR-0029): made, edited and uploaded in the CMS, attached with `rental.attach_ad`, projected and rendered by Baldosa from the bus; the tile sheet from the CMS
- [ ] Baldosa's publisher outbox on the bus (ADR-0029, deferred)

**Done when:** ten friends have rented and filled tiles. 🎉 **v1 (web)**

## M5 · Native iOS

- [ ] Apple Developer account, bundle id, iOS Google client id, Universal Links (`apple-app-site-association`)
- [ ] Swift packages: `BaldosaAPI` (generated), `BaldosaGrid` (Metal), `BaldosaBUI` (SwiftUI renderer)
- [ ] Grid vectors + BUI fixtures passing on iOS
- [ ] Metal renderer matching the WebGL2 design; gestures with UIKit recognisers
- [ ] iOS islands: `sign_in` (GoogleSignIn-iOS), `image_upload` (PhotosPicker + ImageIO), `colour_picker`, `tile_preview`
- [ ] Sign in with Apple (likely App Store requirement alongside Google sign-in)
- [ ] TestFlight distribution to friends

## M6 · Polish & scale (pick as needed)

- Chunk atlases rendered on the server for zoomed-out views
- Multi-tile listings
- Expiry reminder emails (through the proposed messaging service, [Messaging](../../messaging/docs/messaging.md) §15)
- Live updates via SSE (invalidation keys pushed from the server)
- Monetisation, if wanted — options logged in [ADR-0010](../../docs/adr/0010-future-monetisation-options.md): coin packages, Telegram Stars
- Android client (Kotlin + Compose), reusing BUI
