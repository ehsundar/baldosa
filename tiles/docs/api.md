# API (draft)

**Summary.** One versioned HTTP API at `https://baldosa.app/tiles/api/v1` (through the platform gateway) with two faces:

1. **Data API** — small, JSON, OpenAPI-described (`utoipa`): auth, image upload, config and health.
   **Public grid data is not served by the API at all**: clients read `world.json`, chunk and tile documents
   and images directly from the bucket at `https://cdn.baldosa.app`
   ([Published content](published-content.md)).
2. **UI API** — server-driven UI: `GET /v1/ui/screens/{route}` returns Baldosa UI screens and
   `POST /v1/ui/actions/{action_id}` performs user intents. Its contract is `bui.schema.json`
   (see [Server-driven UI](../../bui/docs/server-driven-ui.md)).

Both faces call the same domain services. Admin work goes through admin screens/actions in the UI API,
plus a server-side CLI for automation.

---

## 1. Conventions

- JSON bodies, `snake_case` fields, UTF-8.
- Coordinates in paths are integers and may be outside the world; the server canonicalises them.
- Times are RFC 3339 UTC strings. Coin amounts are integers.
- Base URL: `https://baldosa.app/tiles/api` through the gateway. Auth: `Authorization: Bearer <access JWT>`, checked by the gateway. See [Auth](auth.md).
- Every UI action (`call` / `submit`) sends an `Idempotency-Key` header (visible ASCII, at most
  `limits.api.idempotency_key_max_bytes`); anything that moves coins requires it (400 without). See §3.
- Every request sends `Baldosa-Client: <platform>/<version>`; UI API requests also send `Baldosa-UI` and
  `Baldosa-Islands` (capability negotiation, [SDUI §9](../../bui/docs/server-driven-ui.md#9-versioning-and-capability-negotiation)).
- Data API errors use one shape:

```json
{ "error": { "code": "out_of_bounds", "message": "…", "details": {} } }
```

UI API actions never return raw errors for business failures; they return an `ActionResult` with
`status: invalid | error` that the client renders ([SDUI §4.4](../../bui/docs/server-driven-ui.md#44-action-results)).
Transport-level failures (401, 403, 429, 5xx) use HTTP status codes in both faces.

| HTTP | Typical `code`s |
|---|---|
| 400 | `invalid_request`, `out_of_bounds` |
| 401 | `unauthenticated` |
| 403 | `forbidden` |
| 404 | `not_found` |
| 409 | `limit_reached` (`details: {limit, value}`), `upload_not_received`, `upload_expired`, `upload_size_mismatch`, `original_unavailable` |
| 413 / 415 | `file_too_large`, `unsupported_media_type` |
| 426 | `client_update_required` |
| 429 | `rate_limited` |
| 503 | `read_only` (maintenance) |

## 2. Data API

### 2.1 Public

| Method | Path | Description | Caching |
|---|---|---|---|
| GET | `/v1/config` | LOD thresholds, CDN base URL, min client versions, client-relevant [limits](limits.md) | 5 min |
| GET | `/healthz` | Health: process up and database reachable (`503` otherwise) | none |
| GET | `/readyz` | DB reachable, migrations applied | none |
| GET | `/v1/openapi.json` | Data API contract | 5 min |

`GET /v1/config` (schema `ClientConfig` in `tiles/contracts/openapi.json`; values are the defaults):

```json
{
  "bui_version": "1.0",
  "cdn_base_url": "https://cdn.baldosa.app",
  "min_client_versions": { "web": "0.0.0", "ios": "0.0.0" },
  "features": { "dev_auth": false },
  "auth": { "sign_in_url": "/auth/login?app=tiles", "sign_out_url": "/auth/logout" },
  "grid": { "chunk_size": 32, "lod_thresholds_px": [24, 96, 384], "lod_hysteresis_percent": 10,
            "zoom_out_floor_dp": 4, "zoom_in_max_viewport_percent": 90 },
  "limits": {
    "images": { "accepted_content_types": ["image/jpeg", "image/png", "image/webp"],
                "max_original_bytes": 26214400, "max_original_side_px": 12000,
                "max_original_megapixels": 60, "min_crop_px": 256,
                "variant_sizes_px": [64, 256, 1024], "per_listing": 10 },
    "text": { "title_min": 1, "title_max": 80, "description_max": 2000, "link_url_max": 500,
              "contact_max": 200, "listings_per_user": 100,
              "report_reason_max": 1000 },
    "rentals": { "active_per_user": 50, "max_days": 365, "max_paid_ahead_days": 60,
                 "warn_days": 3, "move_steps": 10 }
  },
  "pricing": { "coins_per_day": 1, "durations_days": [7, 14, 30], "grace_days": 3, "first_tile_days": 30 },
  "first_tile_free_days": 30
}
```

`cdn_base_url` has no trailing slash; locally it is `http://localhost:9000/baldosa-public` (MinIO).
`auth.sign_in_url` is where clients send people to sign in (the `sign_in` island appends
`&return_to=<path>`); `auth.sign_out_url` is `POST`ed to sign out. `auth` is optional in the contract; clients
fall back to these defaults.
`limits.images.variant_sizes_px` lists the published image variants `i/{image}/{size}.webp`, one per image
LOD level: `variant_sizes_px[k]` is drawn at L(k + 1), so it has as many entries as
`grid.lod_thresholds_px` (the server refuses to start otherwise; clients check it too).

`pricing` (from M3, `[pricing]` config) carries coins per tile per day, the offered rental durations and the
renewal grace days ([Coins and rentals §5](coins-and-rentals.md#5-pricing)), so clients can show prices
without hard-coding them; the price of `d` days is `coins_per_day × d`. Like `auth`, it is always sent but
optional in the contract (older servers lack it).

### 2.2 Auth

Signing in and out happens at the platform identity service (`/auth/login`, `/auth/logout`;
[Identity](../../identity/docs/identity.md)); the gateway tells the API who is calling ([Auth §2](auth.md#2-the-gateway-contract)).

| Method | Path | Description |
|---|---|---|
| GET | `/v1/auth/session` | `{user}` when signed in, else `401` |
| GET | `/v1/preview/@{x},{y}` | A page with only a head, for programs that preview links in messages; the gateway sends them here from `/tiles/@x,y` by their User-Agent ([ADR-0071](../../docs/adr/0071-link-previews-from-the-server.md)) |
| GET | `/v1/me` | The numbers over the wall for a member: `{coins, tiles_need_you}`. `coins` is `null` while the wallet cannot be read; `tiles_need_you` says that one comes down within `limits.rentals.warn_days`, or is held for them |

```json
{
  "user": { "id": "0193…", "email": "ana@example.com", "display_name": "Ana", "avatar_url": null, "role": "member" }
}
```

### 2.3 Media (signed in, answered by the CMS)

Since ADR-0029 these paths are the CMS's: the gateway's `cms_content` mount sends `/tiles/api/v1/media/*` to the
CMS as `/v1/mounts/tiles/media/*`, with Baldosa's identity and permission `tiles.media.upload`
([Content templates §7](../../cms/docs/content-templates.md#7-media)). Baldosa itself no longer answers them (`404` straight to
the API).

| Method | Path | Description |
|---|---|---|
| POST | `/v1/media/uploads` | `{content_type, size_bytes}` → `201 {upload_id, put_url, method, headers, expires_at}` — presigned `PUT` to the private bucket |
| POST | `/v1/media/uploads/{id}/complete` | `{crop?: {x, y, size}}` → `202 {image_id, status: "processing"}` |
| GET | `/v1/media/images/{id}` | `{image_id, status, failure_reason?, accent_color?, urls?, crop?, original_width?, original_height?, original_url?}` — polled until `ready` |
| POST | `/v1/media/images/{id}/recrop` | `{crop}` → new `image_id` from the same original |

All used by the `image_upload` island; exact contract and errors in
[Media pipeline §2.3](../../media/docs/media-pipeline.md#23-the-contract-for-the-image_upload-island). Shapes the clients rely on:
`expires_at` is an RFC 3339 instant; `headers` is a flat `{name: value}` map the `PUT` must send exactly
(browsers set `Content-Length` themselves); `crop` is `{x, y, size}` in integer pixels of the EXIF-oriented
uploaded bytes; `urls` maps each variant edge to its URL (`{"64": "https://…/64.webp", "256": …, "1024": …}`;
clients fall back to `{cdn_base_url}/i/{image_id}/{size}.webp` when it is absent); errors use the §1 shape,
and clients show `error.message` for 4xx refusals (it names the cap). Re-crop answers like complete
(`{image_id, status}`).

## 3. UI API (server-driven UI)

| Method | Path | Description |
|---|---|---|
| GET | `/v1/ui/theme` | Brand tokens (accent, radius, coin symbol), versioned |
| GET | `/v1/ui/screens/{route…}` | Screen document for a route; `ETag`-cached |
| POST | `/v1/ui/actions/{action_id}` | Perform an action; body = form values / params; returns `ActionResult` |

### 3.1 Screens (v1)

The **public** tile sheet is not served here: it is pre-built and read from the bucket
(`l/{listing}/r{rev}.bui-1.json`). The API only adds the viewer-specific buttons.

| Route | Screen | Auth |
|---|---|---|
| `/tile/{x}/{y}/actions` | Viewer-specific toolbar/footer for a tile sheet (Keep it up longer, Edit, Report, for an admin "Take it off the wall"). For a picture that was taken off the wall: why, and what its owner can do; for an admin the way back; the web app offers a free tile itself, once the tile's chunk is there | public |
| `/rent/{x}/{y}` | Rent flow (and renewal of one's own tile): durations, prices, balance. For someone who never had a tile: "Add your picture" ([Coins §6.2](coins-and-rentals.md#62-the-first-tile)) | member |
| `/rent/{x}/{y}/with/{listing_id}` | What a first tile costs, and "Light it" (`?from_x&from_y`: moved here from a tile that was taken); for later tiles the rent screen with that ad chosen | member |
| `/up/{x}/{y}` | "You're on the wall", for the tile's owner: share it, add a link | member |
| `/content/…` | An ad's sheet, editor, list and picker: CMS screens through the gateway's `cms_content` mount (`/content/documents/{id}`, `…/edit`, `/content/new/tiles.ad`, `/content/mine/tiles.ad`, `/content/pick/tiles.ad?then=rental.attach_ad&rental_id=…`), [Content templates §6](../../cms/docs/content-templates.md#6-mounts) | per template |
| `/report/{listing_id}` | Report a picture (what is wrong, words if they like; `listing.report`) | public |
| `/wallet` | The platform wallet's balance, your passes ("Buy passes" for web clients while `store.offer_passes`), and a link to `/store/wallet` for history and vouchers (web clients) | member |
| `/me` | "You": name, coins, messages, emails, Help, "Write to us", rules, sign out (here or everywhere). `?installed=1` leaves out "Put Baldosa on your home screen" | member |
| `/me/name`, `/me/delete` | Change one's name; delete the account, with what goes ([ADR-0070](../../docs/adr/0070-deleting-an-account.md)) | member |
| `/contact?about=` | "Write to us", answered by messaging ([Messaging §8a](../../messaging/docs/messaging.md#8a-write-to-us)) | public |
| `/me/tiles` | My tiles: live rentals (with grace warnings) and archived listings | member |
| `/sign-in?then={route}` | Sign-in prompt (with `sign_in` island); after success navigates to `then` (an in-app route), else dismisses | public |
| `/admin` | "Today": open reports, who asked for coins and who wrote to us (the store's and messaging's screens, [ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)), pictures of the last 24 hours, the week from stats, "Make a code". Counts shown: `limits.api.today_reports`, `today_pictures`. The web app sends *Admin* to the admin site | admin |
| `/admin/people/{id}/so-far` | What somebody has on the wall and since when they are here, for the store's requests | admin |
| `/admin/users?q=`, `/admin/users/{id}` | Users (search by email or name), details, grant coins, suspend / reactivate, history | admin |
| `/admin/wallet` | Which ledger pays, holds by state, rentals whose coins could not be collected (resolve) | admin |
| `/admin/world` | Bounds, grow world (preview, then confirm) | admin |
| `/admin/reports?after={id}`, `/admin/reports/{id}` | Open reports (oldest first), the picture, what was said and its link: take it off the wall or put it back, or "It's fine". Who sent it is not shown | admin |
| `/admin/listings/{id}/hide` | Why it is taken off the wall: what the owner will read | admin |
| `/admin/audit` | Audit log | admin |
| `/dev/gallery`, `/dev/gallery/{fixture}` | Every conforming BUI screen fixture (`bui/contracts/bui-fixtures/`) | admin, or anyone while `dev_auth` is on |

Member screens answer `401` when signed out and admin screens `403` for members (transport-level, §1); the
client then shows `/sign-in`. Screens carry a strong `ETag` and `Cache-Control: private, no-cache`
(`If-None-Match` → `304`) and `Vary` on the session and capability headers. Actions answer `426
client_update_required` below the minimum client version; an unknown action id is `404`. Every route above
is served from M4.

### 3.2 Actions (v1)

| Action id | Params | Effect | Coins? |
|---|---|---|:-:|
| `rental.create` | `x, y, days, listing_id?, pay_with?` | Debits price, creates rental (`days`: any whole number the caps allow, sent as the choice's string; `listing_id` one of the member's ads not on a tile). With `pay_with: "pass"` it uses one of the member's tile passes of exactly `days` instead of coins ([Coins §8](coins-and-rentals.md#8-passes-from-the-store)). Then, with an ad, `/up/{x}/{y}`; without one, the ad picker (`/content/pick/tiles.ad?then=rental.attach_ad&rental_id=…`), or the new-ad form when they have none to pick. If the tile is taken and there is an ad, it charges nothing and leads to the nearest free tile | ✅ |
| `rental.renew` | `rental_id, days, pay_with?` | Debits price (`store` mode: holds it in the platform wallet and captures after commit, [Coins §6.1](coins-and-rentals.md#61-paying-from-the-platform-wallet); the wallet unreachable is `wallet_unavailable`) (or, with `pay_with: "pass"`, uses a renewal pass of exactly `days`), extends rental (from its end; from now in the grace window; at most `max_paid_ahead_days` ahead) | ✅ |
| `rental.choose_ad` | `x, y, document_id` | The ad for a first tile, before it is bought: changes nothing, fetches the ad from the CMS if Baldosa has no projection yet, then `/rent/{x}/{y}/with/{document_id}` | |
| `rental.choose_tile` | `listing_id` | One of the member's saved pictures should go up: on a free tile near the last one they had: `/rent/{x}/{y}?picture={listing_id}`, or `/rent/{x}/{y}/with/{listing_id}` for a first tile | |
| `rental.take_down` | `rental_id` | Ends the member's own rental at once: the tile is free, the picture is saved, no coins come back ([ADR-0065](../../docs/adr/0065-any-number-of-days-and-taking-a-tile-down.md)). Then `/me/tiles` | |
| `coins.redeem`, `coins.ask` | `code`; `reason` | Answered by the store ([Store §7](../../store/docs/store.md#7-the-wallet)) | ✅ |
| `rental.attach_ad` | `rental_id, document_id` | Shows one of the member's ads (a CMS `tiles.ad` document) on their rental: fetched from the CMS if Baldosa has no projection yet, then attached and queued for publishing. Ads are made and edited in the CMS (`content.document.*`); an ad already on another tile is `listing_in_use`. Then `grid_focus` on the tile | |
| `listing.report` | `listing_id, kind, reason?` | Files a report, also for a visitor ([ADR-0068](../../docs/adr/0068-anyone-can-report-and-owners-are-told-why.md)), and tells everyone with `[messaging] alert_role`. The web app then hides the picture on this device | |
| `account.rename` | `name` | Identity keeps the name; it is under their pictures once `identity.user.updated` arrives | |
| `account.delete` | — | Identity deletes the person, every app forgets them, then `sign_out`. Refused while they have a role | |
| `session.revoke_all` | — | Ends every platform session of the user (identity service), then `sign_out` | |
| `admin.grant` | `user_id, amount, memo` | Mint → member (`store` mode: an app grant in the platform wallet) | ✅ |
| `admin.wallet.resolve` | `attention_id` | Closes a wallet attention row (audited `wallet.attention_resolve`) | |
| `admin.user.search` | `q` | Opens `/admin/users?q=…` in place | |
| `admin.world.preview` | `north, south, east, west` | `replace` with the bounds after growth and a confirm button | |
| `admin.world.grow` | `north, south, east, west` | Grows bounds (audited `world.grow`) | |
| `admin.listing.hide` / `admin.listing.unhide` | `listing_id`; to hide also `why, words?` | Moderation. Hiding tells the owner why, lets the tile's days wait and resolves the open reports; unhiding tells them too | |
| `admin.report.resolve` | `report_id` | Resolves a report without action | |
| `admin.rental.cancel` | `rental_id, refund, memo` | Cancels, optional refund (not built yet) | ✅ |
| `admin.user.suspend` / `admin.user.reactivate` | `user_id` | Suspend: tiles off the wall; the user browses Baldosa as a visitor. Admins cannot suspend themselves | |

Rent, renew, save, hide and unhide return `invalidate` keys `tile:{x}:{y}`, `chunk:{cx}:{cy}`,
`listing:{id}`, `wallet`, `my_tiles` as relevant, and `published` with the queued chunk versions
(`chunk:{cx},{cy}` → version) so the grid fetches them at once ([Published content §5.3](published-content.md#53-read-your-own-writes)).

Lists paginate with `?before={cursor}` routes (`/wallet?before=…`, `/admin/audit?before=…`), page size
`limits.api.list_page_size`. Admin actions are recorded in `audit_log` in the same transaction.

**Idempotency.** Every action request with an `Idempotency-Key` from a signed-in user is run at most once per
`(user, action, key)`: the result is stored, a retry with the same key and the same body gets the stored
`ActionResult` again (e.g. a lost `rental.create` response), the same key with a different body gets
`status: error, code: idempotency_key_reused`, and a retry while the first request still runs gets
`code: request_in_progress`. A transport failure (4xx/5xx) releases the key. A claim left unfinished for
`limits.api.idempotency_claim_secs` is taken over by the next retry; the abandoned request can then neither
store its result nor release the key (claims are fenced by a per-claim id). Records are kept
`limits.api.idempotency_ttl_secs` (1 day). Coin movements also carry their own unique ledger key
([Coins §3](coins-and-rentals.md#2-the-wallet)).

### 3.3 Field limits

All caps (text lengths, images per listing, upload sizes, rentals, rate limits) are defined in
[Limits](limits.md), enforced server-side and mirrored as declarative rules in BUI forms.

## 4. Admin CLI

For scripting and emergencies the server binary has subcommands that call the same services
(on the VM: `platform run tiles …`, [Admin operations](runbooks/admin-operations.md)):

```
baldosa tiles admin grant --email ana@example.com --amount 200 --memo "Welcome" [--idempotency-key K]
baldosa tiles admin user show|suspend|reactivate ana@example.com   # reinstate = reactivate
baldosa tiles admin world grow --east 8 --south 4
baldosa tiles admin samples put|remove    # sample tiles for a new wall (tiles/docs/samples.md)
baldosa tiles admin listing hide|unhide <listing_id>
baldosa tiles admin sweep                 # one rental sweeper pass (serve's bus runs it every sweeper.interval_secs)
baldosa tiles admin publish --all          # rebuild every bucket object from the database, under new keys
baldosa tiles admin publish --restore-missing  # bucket accident: write only the missing current objects
```

There is no `user role` command: admins are the platform permission `tiles.admin.*`, granted with identity's
roles (`baldosa identity admin grant <email> tiles.admin`; ADR-0037).

## 5. Rate limits

See [Limits §7](limits.md#7-rate-limits).
