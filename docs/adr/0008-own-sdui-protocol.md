# ADR-0008 · Our own server-driven UI protocol (Baldosa UI)

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

With fully native clients ([ADR-0007](0007-native-clients.md)), every non-grid screen would have to be built
on web, iOS and later Android. The author wants to ship screens to all clients from the server. The
requirements:

- Native controls and feel on each platform (SwiftUI on iOS, web platform on web).
- Web **and** iOS support now, Android later.
- A Rust server — the contract should be defined in Rust.
- No executable code downloaded to iOS apps (App Store rules), small surface for one developer.
- Must coexist with hand-written native pieces (grid, sign-in, image picking, payments).

## Decision

Design and own a **small, typed, JSON-based SDUI protocol — Baldosa UI (BUI)** — specified in
[Server-driven UI](../../bui/docs/server-driven-ui.md):

- Closed vocabulary of ~30 semantic components and ~10 actions; layout is semantic, not pixel-based.
- Defined as Rust types (`baldosa-ui` crate, serde + schemars) → JSON Schema → generated Swift and TypeScript types.
- Each client renders components with **its own native toolkit**.
- **Native islands** for platform-specific or GPU work, each with a mandatory fallback.
- Capability negotiation via headers; additive evolution; fallbacks for unknown components.
- No scripts, no expressions in v1.

## Alternatives considered

| Option | What it is | Pros | Cons | Verdict |
|---|---|---|---|---|
| **DivKit** (Yandex, Apache 2.0) | JSON layout framework with iOS, Android, Web renderers; TS/Kotlin server builders | Mature, used at Yandex scale; three platforms today; templates, variables, expressions; web client ~83 KB br | Its own visual component set rather than SwiftUI controls → less native feel; large spec to learn; no Rust builders (would generate from its JSON Schema); custom components need extra work per platform; forms are not its strength | **Runner-up.** Re-evaluate if our protocol grows beyond ~40 components. |
| **Nativeblocks** | SDUI with your own Compose / SwiftUI components | Uses native components | Native apps only (no web); hosted-platform orientation | Rejected: no web |
| **Remote Compose** (AndroidX) | Server sends a compiled binary Compose document | Very expressive, Google-backed | Android only; still alpha (1.0.0-alpha series in late 2026) | Rejected: Android only. Possible fit for our future Android client *inside* BUI, not instead of it |
| **Cash App Redwood / Treehouse** | Kotlin Multiplatform; UI logic in Kotlin, optionally downloaded as JS | Real native widgets | Requires Kotlin everywhere; Treehouse downloads code (App Store grey zone) | Rejected: wrong stack |
| **Airbnb Ghost Platform / Lyft / DoorDash Mosaic** | In-house SDUI systems | Proven pattern; good references | Not open source | Use as inspiration (sections + actions model) |
| **Adaptive Cards** (Microsoft) | JSON cards with renderers | Simple, multi-platform | Card-oriented, not full screens; slow evolution | Rejected |
| **Hotwire Native / web views** | Server-rendered HTML inside native shell | Cheapest; one renderer | Not native UI on iOS; feels like a website | Rejected: conflicts with "native each client" |
| **LiveView Native** | Elixir server streams SwiftUI views | Elegant | Requires Elixir/Phoenix server | Rejected: Rust server |
| **Hand-write every screen per platform** | No SDUI | Maximum native freedom | 2–3× UI work forever; release-gated changes | Rejected |

## Consequences

- We own a protocol: discipline needed to keep it small. Every new component requires a written justification,
  a fixture, and implementations on all live clients.
- Native look on every platform, and the server can change screens without app releases.
- Business logic lives only on the server; clients stay thin, which suits a single developer.
- The data API shrinks to what native parts need (grid, auth, media); everything else flows through
  `/v1/ui/screens` and `/v1/ui/actions` (see [API](../../tiles/docs/api.md)).
- Screens require connectivity (cached copies help); acceptable for this product.
- If BUI grows too large, migrating to DivKit is possible because both are JSON component trees with actions.
