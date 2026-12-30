# Limits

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

> **Since ADR-0029 uploads are the CMS's:** these caps are enforced by the CMS with the same values, from
> `[limits.images]` in `cms/server/config/default.toml` (the `media` crate does the decoding and variants, on
> the CMS's bus rather than a worker). Baldosa keeps `[limits.images]` for what it checks itself (pictures
> per ad it projects, the client config) and renders only tile pictures, from the CMS's lossless master,
> within `[limits.cms]` below.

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
| `link_url` | a web address, stored with `https://`, ≤ **500** chars |
| `contact` | ≤ **200** chars |
| `accent_color` | `#RRGGBB` |
| Listings per user (including unattached drafts) | **100** |
| Display name (`limits.text.name_max`; identity's `limits.name_max` holds as well) | 1–**60** chars |
| Report reason | ≤ **1 000** chars, optional |
| Reports from one address, signed in or not (`limits.rate.reports_per_address`) | **5** a day |
| Why a picture was taken off the wall (`hidden_reason_max`) | ≤ **300** chars |

## 4. Rentals and coins

| Cap | Default |
|---|---|
| Active rentals per user | **50** tiles |
| Max single rental / renewal | **365** days |
| Max total paid-up period ahead of now (`max_paid_ahead_days`): no purchase or extension may make a tile reset later than this | **60** days |
| Rental reminder lead (`expiry_reminder_secs`): `tiles.comes-down` goes this long before a paid period ends, once per end; a shorter period gets none | **86 400** s (a day) |
| "Your tile needs you" (`limits.rentals.warn_days`): from this many days before a tile comes down | **3** days |
| How long a tile's days wait while its picture is taken off the wall (`limits.rentals.pause_max_days`) | **60** days |
| How far from a tile that has just gone the nearest free one is looked for (`limits.rentals.move_steps`; a diagonal is one step) | **10** steps |
| Rentals reminded per pass of `rentals-remind` (`reminders_per_pass`) | **200** |
| Admin grant per action (`limits.coins.admin_grant_max`; also caps `coins.welcome_bonus`) | **1 000 000** coins |
| Grant memo (`limits.coins.memo_max`) | ≤ **200** chars |
| Store pass length (`limits.store.pass_days_max`, the grant types' `params_schema` maximum) | **60** days; at most `max_days` and `max_paid_ahead_days` (checked at start-up) |
| Passes per grant (`limits.store.pass_quantity_max`) | **1 000** |
| Grants per `POST /internal/store/grants/describe` (`limits.store.describe_grants_max`) | **100** |
| `Store-Signature` clock tolerance (`limits.store.signature_tolerance_secs`) | **300** s |
| One call to the store's wallet API (`limits.store.wallet_timeout_secs`) | **10** s |
| Wait for the welcome coins in a new member's first request, before the bus takes over (`limits.store.welcome_timeout_secs`) | **2** s |
| Largest answer read from the store's internal API (`limits.store.wallet_response_bytes`) | **1 MiB** |
| Capture retries of a rental's wallet hold (`limits.store.capture_retry_base_secs` / `capture_retry_max_secs` / `capture_max_attempts`) | **2** s doubling to **30** s, **12** attempts, then lost + attention + dead letter |
| The store's hold TTL as Baldosa knows it (`limits.store.hold_ttl_secs`) | **600** s; **must equal** the store's `limits.wallet.hold_ttl_secs`. Start-up refuses capture retries whose worst case (back-offs +20 % + attempts × `wallet_timeout_secs`, 410 s by default) plus `capture_margin_secs` (**60**) does not fit inside it |
| Wallet reconcile (`limits.store.reconcile_secs`) | every **60** s: holds still `held` after TTL + margin are captured or flagged |

## 5. World and grid

| Cap | Default |
|---|---|
| World size (hard) | **4 096 × 4 096** tiles |
| Grow per action, per edge | ≤ **256** tiles |
| Chunk size | 32 × 32 (fixed, not configurable) |
| Zoom-out floor | 4 dp per tile, and never more than one world on screen ([grid §4](grid-and-rendering.md#4-zoom-limits)) |

## 6. API, sessions and server-driven UI

| Cap | Default |
|---|---|
| JSON request body | **256 KB** |
| Platform sessions per user | **30** (oldest evicted; identity service `limits.sessions_per_user`, [Identity](../../identity/docs/identity.md)) |
| People one app may create before they sign in, per rolling day | **500** (identity `limits.people_created_per_app_per_day`, [Identity §14](../../identity/docs/identity.md#14-people-before-they-sign-in-and-events)) |
| Sign-in link and code by email (identity `limits.email_link_ttl_secs`, `email_code_tries`) | **15** min, **5** tries of the code |
| Sign-in emails (identity `limits.email_resend_secs`, `emails_per_address_per_day`, `emails_per_place_per_day`) | one per **30** s to the same address; **10** a day to an address, **30** a day from one place (an IPv6 /64 network is one) |
| Ids per page of `GET /internal/users` | **1 000** (identity `limits.internal_users_page`) |
| People who never signed in are erased after | **365 days** (identity `people.never_signed_in_erase_days`; 0 keeps them) |
| Platform session lifetime | 30 days sliding (browser), 60 days (native refresh); access tokens 15 min |
| BUI screen document | < 100 KB (paginate lists beyond) |
| List page size | 50 items |
| `Idempotency-Key` | ≤ **200** bytes, visible ASCII |
| Stored action results (idempotency) | **1 day**, swept hourly; an unfinished claim is released after **60 s** |
| Admin user search query | ≤ **100** chars (a longer `?q=` is a 404) |
| Published chunk document | < 256 KB (≈ 1 024 tiles × ~200 B) |
| Reports / pictures on the admin's "Today" (`api.today_reports`, `today_pictures`; the second also for a person's tiles so far) | **5** / **6** | screen |

**CMS** (`cms/server/config/default.toml`, `[limits.content]`, [CMS](../../cms/docs/cms.md)):

| Cap | Default |
|---|---|
| Blocks per page | **100** |
| Markdown block / whole page (`page_chars`) | 100 000 / 200 000 characters |
| The page editor saves after a pause of / one entry in the recent changes per | 1.2 s / 1 h |
| Widths of pictures in text (`[limits.images] original_widths_px`) | 800, 1600 px |
| `bui` block | 20 000 bytes of JSON |
| Title / summary / path | 160 / 400 / 160 characters; ≤ 6 path segments |
| Blog page / admin list / recent changes / revisions listed | 20 / 100 / 20 / 50 |
| People one restricted page is shared with / email typed | 200 / 254 characters |
| Print file name (`file_name_chars`) | 100 characters (BUI allows 120) |
| `tags` block: items / characters each | 40 / 40 |
| `entry` block: role, organisation, place, dates (`entry_field_chars`) | 120 characters each |
| Request body / BUI screen | 1 MB / 1 MB: the page editor's screen holds the whole page (`[limits.api]`, with the BUI, idempotency caps of the other apps) |

**Store and wallet** (`store/server/config/default.toml`, [Store](../../store/docs/store.md) §12; override with
`store.limits.<GROUP>.<KEY>`):

| Cap | Default |
|---|---|
| Product JSON in the admin editor (`shop.product_json_bytes`) | **20 000** bytes |
| Grants / prices per product (`shop.grants_per_product`, `prices_per_product`) | **10** / **20** |
| Units of one grant (`shop.quantity_max`) | **1 000** |
| Largest price (`shop.price_max_minor`, `coin_price_max`) | **100 000 000** minor units / **1 000 000** coins |
| SKU / plan slug / name / description (`shop.*_chars`) | **64** / **64** / **120** / **2 000** characters |
| An app's description of a grant (`shop.display_bytes`, `display_lines`) | **2 000** bytes, **5** lines |
| Unfinished money checkouts per person (`shop.pending_orders_per_user`) | **10** |
| `return` path (`shop.return_path_chars`) | **200** characters |
| Products per plan on the home / orders per page (`shop.home_products_per_plan`, `orders_page_size`) | **3** / **50** |
| One call to an app (`events.timeout_secs`) / largest answer (`events.response_bytes`) | **10** s / **256 KB** |
| `Store-Signature` clock tolerance (`events.signature_tolerance_secs`) | **300** s |
| Grant types fetched again / dead deliveries scanned (`events.grant_types_refresh_secs`, `dead_scan_secs`) | every **300** s / **30** s |
| Dead deliveries looked at per scan (`events.dead_scan_batch`) | **1 000** |
| Coins held by an app at once / hold lifetime (`wallet.hold_max`, `hold_ttl_secs`) | **1 000 000** coins / **600** s |
| Member balance (`wallet.balance_max`) | **10 000 000 000** coins |
| Admin grant / app grant (`wallet.admin_grant_max`, `app_grant_max`) | **1 000 000** coins each |
| Voucher amount / redemptions / days (`wallet.voucher_*`) | **100 000** coins / **10 000** / **3 650** days |
| "Ask for coins" (`wallet.request_chars`, `requests_per_window`, `request_window_days`) | **500** characters; one open per person, **5** in **30** days |
| Voucher code / memo / app idempotency key (`wallet.voucher_code_chars`, `memo_chars`, `idempotency_key_chars`) | **32** / **200** / **256** characters |
| Wallet history shown (`wallet.history_shown`) | **100** lines |
| Ledger import batch (`wallet.import_batch_max`) | **1 000** items |
| Admin list / audit entries / sales days / search (`admin.*`) | **100** rows / **20** / **30** days / **200** characters |
| Request body: public / internal (`api.body_bytes`, `internal_body_bytes`) | **64 KB** / **1 MB** |
| BUI screen (`api.bui_screen_bytes`) | **200 000** bytes |
| Action results kept / unfinished claim / sweep (`api.idempotency_*`) | **1 day** / **60** s / hourly |
| Stripe webhook clock tolerance (`stripe.webhook_tolerance_secs`) | **300** s |
| Checkout Session lifetime (`stripe.session_expires_secs`) | **3 600** s (Stripe allows 1 800–86 400, checked at start-up) |
| One call to Stripe (`stripe.timeout_secs`) | **15** s |
| Reconciler: every / after / per run (`stripe.reconcile_secs`, `reconcile_after_secs`, `reconcile_batch`) | **300** s / **600** s / **100** orders |
| Retries of the `payments` and `settlement` handlers (`stripe.event_*`) | **30** attempts, 5 s doubling to 10 min |
| Bus message payload / headers / names / keys / stored error (`bus.*`) | **64 KB** / **4 KB** / **200** B / **500** B / **4 000** B |

## 7. Rate limits

| Scope | Default |
|---|---|
| Upload slot requests per user | 60 / hour |
| UI actions per user (all) | 300 / min |
| Screens per user / IP | 600 / min |
| Store: `wallet.voucher.redeem` per member (`limits.rate.voucher_redeem_per_user`) | 20 / hour |
| Store: `wallet.voucher.redeem` per client address, IPv6 by `/64` (`limits.rate.voucher_redeem_per_ip`) | 60 / hour |

Rate limits are in-process (`tiles::ratelimit`, a small sliding window) keyed by user id, or by client
address. The client address is the `CF-Connecting-IP` header only when `server.trust_cf_connecting_ip = true`
(production: the API is reachable only through the Cloudflare Tunnel, so the header cannot be forged);
otherwise it is the peer address. Upload slots are enforced; the others are not enforced yet (decision log).
The store limits voucher redemption the same way (`store::ratelimit`): every attempt counts, successful or
not, except a retry answered from its stored result; over either limit the action answers `error`
`rate_limited` ("try again in N minutes"). Its client address comes from `CF-Connecting-IP` only when
`server.trust_cf_connecting_ip` is set (the production unit sets it); otherwise only the per-member limit
applies, since behind the gateway the peer is always loopback. Generated codes carry about 25 bits, so a
long-lived, many-use voucher should still be disabled once it has served its purpose.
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

The full section lives in `tiles/server/config/default.toml`: `[limits.images]`, `[limits.text]`, `[limits.rentals]`,
`[limits.coins]`, `[limits.world]`, `[limits.api]`, `[limits.store]` (store passes and signatures,
[Coins](coins-and-rentals.md) §8), `[limits.rate]` (each rate limit is
`{ requests, per_secs }`) and `[limits.bus]` (largest message payload and headers, longest topic or name,
key and stored error: [Bus](../../bus/docs/bus.md) §5; how the bus runs is `[bus]`, not a cap). Durations are in seconds (`*_secs`) or days (`*_days`); sizes in bytes (`*_bytes`).
Override any value with `tiles.limits.<GROUP>.<KEY>`, e.g. `tiles.limits.images.per_listing=12`.

Content links (ADR-0029, [Templates and documents](../../cms/docs/content-templates.md) §11):

- Baldosa `[limits.cms]`: `request_timeout_secs` (calls to the CMS's internal API), `master_bytes` (largest
  master picture it will download to render a tile picture). The CMS's document events arrive on the bus.
- Tasks `[limits.cms]`: `request_timeout_secs`; plus `[limits.bus]`. Override with
  `todos.limits.cms.<KEY>`.
- The CMS: `[limits.documents]` (fields per template, text and Markdown sizes, items per list field,
  documents per owner, document size, projection text, page size, revisions kept, signature tolerance), `[limits.images]` (as §2) and `[limits.bus]`; override with `cms.limits.<GROUP>.<KEY>`.

Messaging's caps live in `messaging/server/config/default.toml` ([Messaging](../../messaging/docs/messaging.md) §12):
`[limits.messaging]` (recipients per request, parameter bytes, `text` parameter length and parameters per
template, non-transactional emails per person per day, invitations per person and window, inbox page size,
the bell's poll interval (`inbox_poll_secs`, sent to the shells with the count), `send_at` horizon, idempotency key length, identity and connector timeouts, how long an unsubscribe link works (`unsubscribe_token_days`, 365), provider webhooks (`webhook_body_bytes` 256 KB, `webhook_tolerance_secs` 300) and how long their events are kept and how often pruned (`provider_events_days` 90, `provider_events_prune_secs`), campaigns (`campaign_batch_size` 500 people per bus delivery, `campaign_ids_max` 1,000 pasted ids)),
`[limits.messaging.contact]` ("Write to us": 2,000 characters, 10 a day for a person, 5 a day from one place for visitors, kept 365 days), `address_messages_days` (messages to an address: 30 days),
`[limits.messaging.device]` (a notification on a mosaic device: app id 15 characters, route 127 bytes, title 60 and
text 180 characters), `[channels.*] bulk_per_second` (campaign messages a second: `email` 1, `device` 10),
`[limits.api]` (request bodies: 64 KB public, 128 KB internal; BUI screen size; action idempotency),
`[limits.admin]` (page size, search length, note length) and `[limits.bus]`; override with `messaging.limits.<GROUP>.<KEY>`.

The store's caps live in `store/server/config/default.toml` ([Store](../../store/docs/store.md) §12): `[limits.shop]`
(product JSON, grants and prices per product, price ceilings, pending checkouts per person, list sizes),
`[limits.events]` (calls to apps: timeouts, answer size, signature tolerance; the grant-type refresh and dead scan),
`[limits.wallet]` (holds and their lifetime, balance ceiling, grant and voucher caps, memo length,
`import_batch_max` items per call of the one-off ledger import), `[limits.stripe]` (webhook signature
tolerance, Checkout Session lifetime, call timeout, the reconciler's interval, age and batch, the `payments`
handler's retries), `[limits.admin]`, `[limits.api]` (request bodies: 64 KB public, 1 MB on the internal
listener so an import batch fits) and `[limits.bus]`; override with
`store.limits.<GROUP>.<KEY>`.

The bus app's live in `bus/server/config/default.toml` ([Bus](../../bus/docs/bus.md) §4): `[limits.api]`
(request body, BUI screen size) and `[limits.admin]` (rows per page, topics on the overview, rows of a
timeline); how long the bus keeps finished messages and how often it prunes them is its `[upkeep]`
(`retention_days` 30, `prune_every_secs`), not a cap. Override with `bus.limits.<GROUP>.<KEY>`.

`GET /v1/config` includes a `limits` object with the client-relevant subset: `images` (accepted types, file
size, dimensions, min crop, variant sizes, images per listing), `text` (all text caps) and `rentals` (active rentals,
max days, max paid-ahead days). See [API §2.1](api.md#21-public).

## 9. Open questions

- Are 10 images per listing and 25 MB per original the right "generous"? Raise freely; the storage budget
  ([media §8](../../media/docs/media-pipeline.md#8-storage-budget)) is the real constraint.
