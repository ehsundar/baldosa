# Product definition

**Summary.** Baldosa is a pannable, zoomable wall of square tiles. Anyone signed in can rent a
tile with internal coins and fill it with a picture, a title, a description, a link and contact
details. From afar the wall is a mosaic of colours; up close it is a gallery of small adverts.
It is a hobby project for a small circle of people, so the first version optimises for fun,
simplicity and a solid technical foundation rather than scale or revenue.

---

## 1. Vision

> A shared, slowly growing wall where friends put up little posters of the things they care about.

Think of a community notice board crossed with a pixel mosaic. Every tile is a tiny poster.
The wall starts small around the origin `(0, 0)` and grows outwards, one edge at a time, as more
people join.

## 2. Glossary

| Term | Meaning |
|---|---|
| **Baldosa / tile** | One square cell of the grid, addressed by integer coordinates `(x, y)`. |
| **World** | The finite rectangle of tiles that currently exists. Its edges wrap around. |
| **Bounds** | The four edges of the world: `min_x`, `max_x`, `min_y`, `max_y` (inclusive). |
| **Chunk** | A fixed block of 32 × 32 tiles; the unit of loading and caching. |
| **Accent colour** | One representative colour per tile, shown when zoomed out. Derived from the picture, overridable by the renter. |
| **Listing** | The content shown on a rented tile: picture, title, description, link, contact. |
| **Rental** | The right to show a listing on a tile for a period of time, paid in coins. |
| **Coin** | The internal unit of value. Cannot be withdrawn or exchanged for money. Working name: *coin* (see open questions). |
| **Voucher** | A code that credits coins when redeemed — the main way to gift coins. |
| **Admin** | The project owner. Can grant coins, grow the world, moderate listings. |

## 3. Users

| Persona | Wants to | Typical actions |
|---|---|---|
| **Visitor** (not signed in) | Look around | Pan, zoom, open a tile, follow a link |
| **Member** (signed in with Google) | Show something | Redeem a voucher, rent a tile, upload a picture, edit a listing, renew |
| **Admin** (the author) | Run the place | Issue coins and vouchers, grow the world, hide listings, see audit log |

The audience in v1 is the author's friends, colleagues and family — tens to low hundreds of people.

## 4. Core experience

### 4.1 Browsing the wall

1. The app opens centred on `(0, 0)` (or on a shared link's coordinates).
2. The user drags to pan and pinches / scrolls to zoom.
3. **Zoomed out** — each tile is drawn as a flat square of its accent colour. Empty tiles are a neutral
   background colour. This keeps rendering cheap and gives the wall its mosaic look.
4. **Zoomed in** — tiles show thumbnails, then sharper images as the user gets closer.
5. Reaching an edge of the world does not stop the user: the world **wraps around**, so panning right
   past `max_x` continues at `min_x`. The wall feels endless but is actually small.
6. Zoom is **limited** in both directions: you cannot zoom out so far that the same tile appears twice on
   screen, and you cannot zoom in beyond the point where one tile fills the screen.
7. Tapping / clicking a tile opens a **detail sheet** (a bottom sheet on mobile, a side panel on wide
   screens) with the full picture, title, description, link, contact info and owner.

> **Interpretation note.** The original brief says "if you zoom in too far you can see an accent colour".
> This document assumes the intended meaning is **zoomed *out*** → accent colours, **zoomed *in*** →
> real pictures, which matches the rest of the brief. Confirm or correct.

### 4.2 Renting a tile

Internally (code, docs, data model) a period of ownership is a *rental*. **The UI never says "rent"**: a
member *buys* a tile, which *resets on* a date, and can *extend* it (each option reads "Extended period:
N coins"). Prices are one coin a day, shown plainly with no urgency or upsell copy.

1. A signed-in member taps an empty tile → "Put your picture here".
2. They pick a duration (e.g. 7, 30 or 60 days), each shown with its reset date and price in coins, and see
   their balance.
3. They confirm; coins are debited and the rental starts immediately.
4. They add pictures (each cropped to a square in the app; the first one is the tile) and fill in title,
   description, link and contact. The accent colour is computed from the tile picture and can be changed with a colour picker.
5. The listing is live. Before it resets the member can extend it. After the reset the tile becomes empty
   again (the listing is archived, not deleted).

### 4.3 Getting coins

- **Gifts from the admin** — the admin credits coins directly to a member, or
- **Vouchers** — the admin creates a code (e.g. `HOLA-2026`, 200 coins, 20 redemptions) and shares it.
- **Welcome bonus** — new members receive 30 coins on first sign-in, enough for one tile for 30 days.
- *Later (options, not decided):* buying coin packages (Stripe on web, Apple In-App Purchase on iOS) or paying
  for tiles with Telegram Stars; earning coins through activity. Not in v1 — see
  [ADR-0010](../../docs/adr/0010-future-monetisation-options.md).

## 5. Scope

### 5.1 In scope for v1 (MVP)

- Wrapping, bounded world with independently growable edges.
- Smooth pan / zoom with level-of-detail rendering on **web**.
- Tile detail sheet with picture, text, link, contact.
- Google sign-in.
- Coin balance, transaction history, vouchers, admin grants, welcome bonus.
- Renting a single tile for a fixed duration; renewing; automatic expiry.
- Up to 10 square pictures per listing (generous caps, see [Limits](limits.md)): the **first is the tile**, the
  rest are detail pictures in the tile sheet. Users crop each picture to a square in the app; the server
  processes it once and computes the accent colour.
- Basic moderation: admin can hide a listing; members can report one.
- Shareable deep links to coordinates: `https://baldosa.app/tiles/@12,-4`.
- Deployment to Hetzner + Cloudflare at `baldosa.app/tiles/`.

### 5.2 Next (v1.x)

- **Native iOS app** (SwiftUI + Metal), sharing all non-grid screens through server-driven UI; TestFlight first.
- Multi-tile listings (rent a 2 × 2 or 3 × 1 block as one poster).
- Notifications before a rental expires (email first).
- Server-generated chunk atlases for faster zoomed-out loading.

### 5.3 Explicitly out of scope (for now)

- Real-money payments of any kind (Stripe, IAP, crypto).
- Cashing out or transferring coins between members.
- Bidding / auctions for tiles.
- Real-time collaboration (seeing other people's cursors, live updates).
- Android (a third native client; possible later thanks to server-driven UI, but not a goal).
- A huge world. The world stays small and grows deliberately.

## 6. Non-functional requirements

| Area | Requirement |
|---|---|
| Performance | 60 fps pan/zoom on a mid-range phone and laptop with a fully populated 256 × 256 world. First meaningful paint < 2 s on a good connection. |
| Cost | Runs on one small Hetzner VM plus Cloudflare free tiers. Target < €10 / month. |
| Availability | Hobby-grade. Minutes of downtime during deploys are acceptable. Data loss is not: nightly backups. |
| Privacy | Store only what is needed: Google subject id, email, display name, avatar. Contact info on listings is public by the renter's choice. |
| Safety | Uploaded images are re-encoded (strips metadata, defuses malformed files). Listings can be hidden quickly. |
| Portability | Everything runs in containers; the VM can be rebuilt from the runbook. |

## 7. Success criteria for v1

- The author can gift coins to ten friends, and at least ten tiles get rented and filled.
- Panning and zooming feels smooth on the author's phone browser and laptop.
- The author can grow the world in any direction without downtime.
- A full restore from backup has been rehearsed once.

## 8. Open questions

All nine questions were settled on their defaults on 2026-11-30 — see the [decision log](../../docs/decision-log.md).

| # | Question | Decision |
|---|---|---|
| Q1 | Name of the coin? (*coin*, *teja*, *azulejo*, ⭐ *star*…) | "coin" |
| Q2 | Rent price model: flat per tile per day, or more expensive near `(0, 0)`? | Flat, 1 coin / day (was 10; decision log 2026-12-02) |
| Q3 | Allowed rental durations? | Any number of days, 7, 14 and 30 offered (ADR-0065); a tile never resets more than 60 days from now (decision log 2026-12-02) |
| Q4 | Is the wall public to visitors, or only to signed-in members? | Public read, sign-in to rent |
| Q5 | Open sign-up for any Google account, or invite-only? | Open sign-up, and 30 welcome coins for everyone (was voucher-only; decision log 2026-12-28) |
| Q6 | Can members transfer coins to each other? | No (keeps the economy simple and closed) |
| Q7 | What happens to an expired listing: archived for re-use on renewal, or deleted? | Archived; the owner can re-use it on a new rental |
| Q8 | Should the renter of an expiring tile have a priority window to renew? | Yes, 3-day grace window in which only they can rent it |
| Q9 | Is the zoom interpretation in §4.1 correct? | Zoomed out → colours |
