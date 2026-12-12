# 14 · Limits

**Summary.** Everything has an upper cap, and the caps are **generous**: they exist to stop accidents
and abuse, not to squeeze honest users. All caps live in **one server config section** (`[limits]`),
are enforced **server-side**, and the ones clients need for UX are published in `GET /v1/config` so forms
can warn early. Changing a cap is a config change, not a code change. Defaults below.

---

## 1. Principles

1. **Server is the authority.** Client checks are a courtesy; every cap is re-checked on the server (and in
   the database where it protects an invariant).
2. **Generous by default.** A normal person should never meet a cap. If a friend hits one, raise it.
3. **Fail clearly.** Every rejection names the cap and its value ("Up to 10 images per listing").
4. **One place.** Caps are not scattered as literals in code; they are fields of a `Limits` struct loaded from config.
5. **Admins are not exempt by default**, but caps can be overridden per user (`user_limit_overrides`) when needed.

## 2. Images and uploads

| Cap | Default | Where enforced |
|---|---|---|
| Accepted formats | JPEG, PNG, WebP (HEIC converted on iOS) | complete (magic bytes) |
| Max original file size | **25 MB** | upload slot request + `HEAD` on complete |
| Max original dimensions | **12 000 px** longest side, **60 MP** total | worker (decoder limits) |
| Min crop size | **256 px** square (a tile looks soft below this) | complete + worker |
| Variant sizes | 64 / 256 / 1024 px | worker |
| Images per listing | **10** (1 tile + 9 detail) | listing save |
| Pending (uncompleted) upload slots per user | **20** | upload slot request |
| Upload slot lifetime | 15 min | presigned URL expiry |
| Uploads per user per day | **200** | upload slot request |
| Images in `processing` per user | **10** | complete |
| Stored originals per user | **2 GB** | upload slot request |
| Image worker concurrency | 2 | worker |
| Processing timeout per image | 60 s → `failed` | worker |

Over a per-user cap, the API answers `409 limit_reached` with `details: {limit, value}` (the `limits.images`
key and its value). Worker settings that are not caps (lease, retries, WebP quality, cleanup retention) live in
`[media]`.

## 3. Listings and text

| Field / cap | Default |
|---|---|
| `title` | 1–**80** chars |
| `description` | 0–**2 000** chars, plain text |
| `link_url` | `https://` only, ≤ **500** chars |
| `contact` | ≤ **200** chars |
| `accent_color` | `#RRGGBB` |
| Listings per user (including unattached drafts) | **100** |
| Display name | 1–**50** chars |
| Report reason | ≤ **1 000** chars |

## 4. Rentals and coins

| Cap | Default |
|---|---|
| Active rentals per user | **50** tiles |
| Max single rental / renewal | **365** days |
| Max total paid-up period ahead of now (`max_paid_ahead_days`): no purchase or extension may make a tile reset later than this | **60** days |
| Admin grant per action | **1 000 000** coins |
| Voucher amount | ≤ **1 000 000** coins |
| Voucher max redemptions | ≤ **10 000** |
| Member balance | ≤ **10 000 000 000** coins (keeps arithmetic far from `i64` limits) |
| Grant memo / voucher note | ≤ **200** chars |
| Voucher code | **4–32** chars of `A-Z 0-9 -` after normalisation; must include the generated 10–18 (checked at start-up) |

## 5. World and grid

| Cap | Default |
|---|---|
| World size (hard) | **4 096 × 4 096** tiles |
| Grow per action, per edge | ≤ **256** tiles |
| Chunk size | 32 × 32 (fixed, not configurable) |
| Zoom-out floor | 4 dp per tile, and never more than one world on screen ([grid §4](03-grid-and-rendering.md#4-zoom-limits)) |

## 6. API, sessions and server-driven UI

| Cap | Default |
|---|---|
| JSON request body | **256 KB** |
| Platform sessions per user | **30** (oldest evicted; identity service `limits.sessions_per_user`, [Identity](16-identity.md)) |
| Platform session lifetime | 30 days sliding (browser), 60 days (native refresh); access tokens 15 min |
| Signed-in user cache | 60 s (`auth.user_cache_secs`), 10 000 entries |
| BUI screen document | < 100 KB (paginate lists beyond) |
| List page size | 50 items |
| `Idempotency-Key` | ≤ **200** bytes, visible ASCII |
| Stored action results (idempotency) | **1 day**, swept hourly; an unfinished claim is released after **60 s** |
| Admin user search query | ≤ **100** chars (a longer `?q=` is a 404) |
| Published chunk document | < 256 KB (≈ 1 024 tiles × ~200 B) |

**CMS** (`cms/server/config/default.toml`, `[limits.content]`, [CMS](18-cms.md)):

| Cap | Default |
|---|---|
| Blocks per page | **100** |
| Markdown block | 50 000 characters |
| `bui` block | 20 000 bytes of JSON |
| Title / summary / path | 160 / 400 / 160 characters; ≤ 6 path segments |
| Blog page / admin list / recent changes / revisions listed | 20 / 100 / 20 / 50 |
| Request body | 256 KB (`[limits.api]`, with the BUI, idempotency caps of the other apps) |

## 7. Rate limits

| Scope | Default |
|---|---|
| Upload slot requests per user | 60 / hour |
| `voucher.redeem` per user | 20 / hour |
| `voucher.redeem` per client address (IPv6 by `/64`) | 60 / hour |
| UI actions per user (all) | 300 / min |
| Screens per user / IP | 600 / min |

Rate limits are in-process (`tower_governor`) keyed by user id, or by `CF-Connecting-IP` when anonymous.
`voucher.redeem` is enforced from M3 by a small in-process sliding window (`baldosa_api::ratelimit`), per user
and per client address: over either limit the action answers `429 rate_limited` with `Retry-After`. The client
address is the `CF-Connecting-IP` header only when `server.trust_cf_connecting_ip = true` (production: the API
is reachable only through the Cloudflare Tunnel, so the header cannot be forged); otherwise it is the peer
address. The others are not enforced yet (decision log).
Anonymous browsing reads from the bucket and is not rate-limited by us (Cloudflare absorbs it).

## 8. Configuration

```toml
[limits.images]
max_original_bytes      = 26_214_400
max_original_side_px    = 12_000
max_original_megapixels = 60
min_crop_px             = 256
per_listing             = 10
pending_slots_per_user  = 20
uploads_per_user_day    = 200
originals_bytes_per_user = 2_147_483_648

[limits.text]
title_max = 80
description_max = 2_000
# …
```

The full section lives in `baldosa/server/config/default.toml`: `[limits.images]`, `[limits.text]`, `[limits.rentals]`,
`[limits.coins]`, `[limits.world]`, `[limits.api]`, `[limits.rate]` (each rate limit is
`{ requests, per_secs }`) and `[limits.bus]` (largest message payload and headers, longest topic or name,
key and stored error: [Bus](21-bus.md) §5; how the bus runs is `[bus]`, not a cap). Durations are in seconds (`*_secs`) or days (`*_days`); sizes in bytes (`*_bytes`).
Override any value with `BALDOSA_LIMITS__<GROUP>__<KEY>`, e.g. `BALDOSA_LIMITS__IMAGES__PER_LISTING=12`.

`GET /v1/config` includes a `limits` object with the client-relevant subset: `images` (accepted types, file
size, dimensions, min crop, variant sizes, images per listing), `text` (all text caps) and `rentals` (active rentals,
max days, max paid-ahead days). See [API §2.1](06-api.md#21-public).

## 9. Open questions

- Are 10 images per listing and 25 MB per original the right "generous"? Raise freely; the storage budget
  ([media §8](08-media-pipeline.md#8-storage-budget)) is the real constraint.
