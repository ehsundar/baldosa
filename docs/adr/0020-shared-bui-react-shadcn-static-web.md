# ADR-0020 · One shared BUI for every app: the protocol crate and a React + shadcn/ui library, static builds only

- **Status:** Accepted
- **Update 2026-12-05:** done in that order — Finexito's todo app is built on BUI, and Baldosa's web client
  moved from Lit to `@ehsandar/bui` (its Lit renderer and `src/ui/` are gone).
- **Date:** 2026-12-05

## Context

Supersedes [ADR-0015](0015-shadcn-design-language-lit-component-library.md) (shadcn's look, hand-ported to Lit)
and the web column of [ADR-0007](0007-native-clients.md) (Lit only, no React). Settles the follow-up left open
by [ADR-0019](0019-native-processes-one-caddy-monorepo.md): one web stack and design system across apps.

The repository is meant to host many apps (Baldosa, Finexito, more later). The owner wants what outlives any
single app to be **BUI**: a server-driven UI protocol and a component library that get richer with every app,
so a new app is a thin instance that adds only what is specific to it. Any app can then be dropped without
losing that work. The owner wants **real shadcn/ui** "for the most part", plus our own components on top.
React is fine. **Next.js and anything rendering on a server are rejected**: the output must always be a
static build.

Hand-porting shadcn to Lit (ADR-0015) gave us the look but not the components. Every Radix-backed primitive
(popover, command, combobox, dropdown menu, drag and drop) is ours to write and keep accessible. That defeats a
library meant to grow with each app. Finexito, the next app, already ran a React renderer for its own SDUI
(A2UI). Its todo app needs menus, prompts, pickers and an app shell that Baldosa's Lit library lacks.

## Decision

1. **BUI is shared, not Baldosa's.** `bui/` at the repository root holds:
   - the Rust crate `bui` in `bui/rust` (protocol types, builders, validation, capabilities, JSON Schema,
     fixtures; formerly `baldosa-ui`). Its Baldosa-specific vocabulary (`coin_amount`, `grid_focus`, the
     `tile_preview` and `grid_locator` islands, the theme's coin) moves out to an app extension when
     Baldosa's web client migrates, so the schema and the client types change once, together; and
   - the web package `@ehsandar/bui`: shadcn/ui components, the BUI renderer (one React component per BUI
     component), the app shell (routing, sheets, toasts, sign-in redirect) and an extension point for an
     app's own components and islands.
   Apps (`baldosa/`, `finexito/`, …) depend on both. A component two apps need moves into BUI.
2. **Web stack for every app:** TypeScript (strict), React, Vite, Tailwind CSS v4 and **shadcn/ui** (copied
   into `@ehsandar/bui` the shadcn way, on Radix). Our own components live next to them in the same package.
3. **Static builds only.** Every web app is `vite build` → static files served by Caddy from
   `/srv/www/<app>/current` (ADR-0019 rule 3). **No Next.js, Remix/React Router framework mode, Astro SSR or
   any server rendering, and no Node process in production.** Data comes from the app's API and BUI screens
   at runtime.
4. **Still banned on the web:** React Native, Expo, Flutter, Capacitor, Compose Multiplatform. Baldosa's grid
   stays the hand-written WebGL2 renderer (framework-free, hosted in a React component). PixiJS stays out.
5. **iOS is unchanged:** Swift + SwiftUI + Metal, rendering BUI natively against the same fixtures.
6. **Order:** BUI is extracted first, Finexito's todo app is rebuilt on it (Rust server, ADR-0019), then
   Baldosa's web client moves from Lit to `@ehsandar/bui`. Until that migration lands, Baldosa's Lit client
   and its `src/ui/` stay as they are.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Keep Lit and hand-port shadcn (ADR-0015), extract it as a shared package | No migration for Baldosa; fewest dependencies | Every Radix primitive is ours to write and keep accessible; upstream improvements never arrive; the library grows slowly, against the goal |
| Next.js (or another SSR framework) with shadcn | shadcn's default home; file routing | Rejected by the owner: a Node server in production, and it duplicates what BUI already does (the server decides screens) |
| A web-component shadcn port (third party) | Keeps Web Components | Uncertain upkeep; shadow-DOM inputs break forms; not "real" shadcn |
| Keep Finexito on A2UI with its React renderer | Code exists | Two SDUI protocols to grow; A2UI's data-binding model differs from BUI's data-only documents; nothing shared with Baldosa |

## Consequences

- One vocabulary and one renderer for every app; a new app is a server crate and a few files of web glue.
- shadcn components are copied in, so upgrades are a deliberate diff, not a version bump.
- Larger web bundles than Lit (React + Radix); budget and measure per app.
- Baldosa's Lit shell, BUI renderer, islands and `src/ui/` (about 10k lines) will be rewritten in React, a real
  cost. The BUI conformance fixtures keep both renderers honest while it happens.
- The `bui` crate must stay free of app concepts (coins, tiles, todos); app-specific components and islands
  go through the extension point and still need fallbacks (BUI §9).
- Follow-up: rename the `Baldosa-*` capability headers when the wire format next takes a breaking change,
  not before. Update `tiles/docs/architecture.md`, `docs/development.md`, `bui/docs/server-driven-ui.md` §13
  and `bui/docs/design-system.md` as each piece moves.
