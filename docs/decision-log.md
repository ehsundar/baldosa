# Decision log

Small, easily reversed decisions taken during the build, one dated line each. Significant or hard-to-reverse
decisions get an ADR instead (see [docs/adr/](adr/)).

| Date | Decision | Why |
|---|---|---|
| 2026-11-30 | Product open questions Q1–Q9 ([Product §8](01-product.md#8-open-questions)) are settled on their listed defaults: coin = "coin"; flat 10 coins/day; durations 7/30/90 days; public read, sign-in to rent; open sign-up with voucher-only welcome bonus; no transfers; expired listings archived; 3-day renewal grace window; zoomed out → colours. | Autonomous build: documented defaults are accepted as decisions. |
| 2026-11-30 | Grid: y grows downwards everywhere; initial production world is 16 × 16 (config), local seed world is 64 × 64; first view is a mid zoom (L1/L2) centred on `(0, 0)`. | Defaults from [Grid §9](03-grid-and-rendering.md#9-open-questions); seed size from [Development §6](10-development.md#6-seed-data). |
| 2026-11-30 | Chunk documents stay JSON; server-side chunk atlases deferred to M6. | Default from [Architecture §7](02-architecture.md#7-open-questions). |
| 2026-11-30 | Clients poll `world.json` on focus and every 60 s; no SSE in v1. | Default from [Published content §8](13-published-content.md#8-open-questions). |
| 2026-11-30 | No BUI expressions; dynamic forms use `call` → `replace`. Admin screens are served to every platform. | Defaults from [BUI §17](12-server-driven-ui.md#17-open-questions). |
| 2026-11-30 | Limits stay at the documented generous defaults (10 images per listing, 25 MB per original). Expiry reminder emails deferred to v1.x. | Defaults from [Limits §9](14-limits.md#9-open-questions) and [Coins §9](05-coins-and-rentals.md#9-open-questions). |
| 2026-11-30 | iOS (M5) is out of scope for this build; server and contracts stay platform-neutral. | Scope of the autonomous build run. |
