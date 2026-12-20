# Data model

**Summary.** PostgreSQL holds everything except image bytes. Tiles are *not* stored as rows — a tile
is just a coordinate; only rentals and listings are stored. Coins live in the platform wallet in the store's
database ([Store](../../store/docs/store.md) §7, ADR-0026, ADR-0028); Baldosa keeps only the holds of its rentals
(`wallet_holds`) and the admin's attention list (`wallet_attention`). Critical invariants (no double-rented
tile, every rental paid with a hold or a pass, passes never over-used) are enforced by the database itself,
not just by application code.

---

## 1. Entity-relationship diagram

```mermaid
erDiagram
    members ||--o{ rentals : rents
    members ||--o{ images : uploads
    members ||--o{ listings : authors
    members ||--o| people : "who they are (cache)"
    rentals }o--o| listings : shows
    listings ||--|{ listing_images : "ordered images (0 = tile)"
    listing_images }o--|| images : uses
    members ||--o{ uploads : requests
    uploads ||--o{ images : "original for (crops)"
    members ||--o{ pass_grants : "holds (store passes)"
    pass_grants ||--o{ pass_uses : "used as"
    rentals ||--o{ pass_uses : "paid or extended by"
    rentals ||--o{ wallet_holds : "paid or extended by (wallet)"
    wallet_holds ||--o| wallet_attention : "needs an admin"
    members ||--o{ reports : files
    listings ||--o{ reports : "reported in"

    members {
        uuid user_id PK "the platform user id (identity service)"
        text display_name "chosen in Baldosa"
        timestamptz suspended_at "suspended in Baldosa"
        uuid suspended_by
        timestamptz created_at "first request; welcome bonus"
    }
    people {
        uuid id PK "the platform user id"
        text email
        text name
        text picture
        text status "active | suspended (on the platform)"
        timestamptz updated_at
    }
    world {
        int id PK "always 1"
        int min_x
        int max_x
        int min_y
        int max_y
        bigint version
        timestamptz updated_at
    }
    world_changes {
        bigint id PK
        uuid admin_id FK
        jsonb before
        jsonb after
        timestamptz created_at
    }
    chunks {
        int cx PK
        int cy PK
        bigint version
        bigint published_version "written by the publisher"
        int published_tiles "tiles in the published document"
    }
    rentals {
        uuid id PK
        int x
        int y
        uuid renter_id FK
        tstzrange period "paid period [start, end)"
        tstzrange blocking_period "[start, end + grace); EXCLUDE overlap per (x,y)"
        text status "active | grace | expired | cancelled"
        uuid listing_id FK "nullable: set up after renting; kept after expiry"
        bigint price_paid "coins: first payment + renewals (0 with a tile pass)"
        uuid hold_id FK "first coin payment, a wallet hold (unique); null with a tile pass"
        timestamptz created_at
        timestamptz updated_at
    }
    pass_grants {
        uuid grant_id PK "the store's grant id (applied once)"
        uuid order_id
        uuid user_id FK
        text kind "tile | renewal"
        int days
        int quantity
        int used "maintained by a trigger on pass_uses"
        int revoked "taken back by grant.revoke_requested"
        uuid message_id "the delivering bus message"
        timestamptz created_at
        timestamptz revoked_at
        text revoke_reason
    }
    pass_uses {
        uuid id PK
        uuid grant_id FK "(grant_id, user_id, kind, days) → pass_grants"
        uuid user_id
        text kind
        int days
        uuid rental_id FK
        text idempotency_key "rent:/renew:{user}:{key} (unique)"
        timestamptz created_at
    }
    wallet_holds {
        uuid hold_id PK "the store's hold id"
        text idempotency_key "rent:/renew:{user}:{key} (unique)"
        uuid user_id FK
        uuid rental_id FK
        text purpose "rent | renew"
        bigint amount
        int days
        text status "held | captured | lost"
        timestamptz created_at
        timestamptz settled_at
    }
    wallet_attention {
        bigint id PK
        uuid hold_id FK "unique"
        text reason "hold_released | hold_unknown | capture_failed"
        text detail
        timestamptz created_at
        timestamptz resolved_at
        uuid resolved_by FK
    }
    pass_grant_rejections {
        uuid grant_id PK "a grant answered rejected"
        uuid order_id
        uuid user_id "not a FK: the user may be unknown"
        text grant_type
        text reason
        uuid message_id
        timestamptz created_at
    }
    listings {
        uuid id PK
        uuid owner_id FK
        text title
        text description
        text link_url
        text contact
        text accent_color "#RRGGBB override, null = image's"
        text moderation "visible | hidden"
        int rev "bumped on every change; part of published key"
        int published_rev "written by the publisher"
        timestamptz created_at
        timestamptz updated_at
    }
    listing_images {
        uuid listing_id PK
        int position PK "0 = tile image, then detail images (limits.images.per_listing in total)"
        uuid image_id FK
    }
    publish_jobs {
        bigint id PK
        text kind "world | chunk | listing | unpublish_listing | purge_image"
        text key
        int attempts
        text last_error
        timestamptz created_at
        timestamptz run_after "retry back-off"
    }
    uploads {
        uuid id PK
        uuid owner_id FK
        text object_key "baldosa-private incoming/ then originals/"
        text content_type
        bigint declared_bytes
        bigint actual_bytes "from HEAD on complete"
        text status "pending | completed | expired (rejected or abandoned; bytes deleted)"
        timestamptz expires_at "slot expiry"
        timestamptz created_at
        timestamptz completed_at
    }
    images {
        uuid id PK
        uuid owner_id FK
        uuid upload_id FK "original it was cropped from"
        jsonb crop "{x, y, size} in oriented pixel space"
        text status "processing | ready | failed"
        text failure_reason
        int original_width
        int original_height
        bytea sha256 "of the original"
        text accent_color
        timestamptz created_at
        timestamptz ready_at
        int attempts "worker claims so far"
        timestamptz run_after "worker lease / retry back-off"
        text last_error "internal; not shown to users"
        text variants "live | withdrawn | purged (moderation)"
        timestamptz unreferenced_since "null while a listing uses it"
    }
    reports {
        uuid id PK
        uuid listing_id FK
        uuid reporter_id FK
        text reason
        text status "open | resolved"
        timestamptz created_at
        timestamptz resolved_at
        uuid resolved_by FK
    }
    audit_log {
        bigint id PK
        uuid actor_id FK "null for the CLI"
        text action "grant | wallet.* | user.suspend | user.reactivate | listing.hide | listing.unhide | report.resolve | world.grow"
        jsonb details
        timestamptz created_at
    }
    action_idempotency {
        uuid user_id PK
        text action_id PK
        text key PK "Idempotency-Key"
        bytea request_hash
        jsonb result "ActionResult; null while running"
        uuid claim_id "fresh per claim and takeover; store/release must match it"
        timestamptz created_at
    }
```

## 2. Key constraints

```sql
-- No two live rentals on the same tile overlap in time (including the renewal grace window).
CREATE EXTENSION IF NOT EXISTS btree_gist;
ALTER TABLE rentals ADD CONSTRAINT rentals_no_overlap
  EXCLUDE USING gist (x WITH =, y WITH =, blocking_period WITH &&)
  WHERE (status <> 'cancelled');

-- A coin payment (a hold) is never free.
ALTER TABLE rentals ADD CONSTRAINT rentals_coins_paid CHECK (hold_id IS NULL OR price_paid > 0);

-- Store passes (migration 0022): a lot never hands out more than it holds, and a use always matches its
-- lot's holder, kind and length.
ALTER TABLE pass_grants ADD CONSTRAINT pass_grants_within_quantity CHECK (used + revoked <= quantity);
ALTER TABLE pass_uses ADD CONSTRAINT pass_uses_of_lot FOREIGN KEY (grant_id, user_id, kind, days)
  REFERENCES pass_grants (grant_id, user_id, kind, days);
```

**Passes** ([Coins](coins-and-rentals.md) §8). `pass_grants.used` is incremented by an `AFTER INSERT` trigger
on `pass_uses`, so it always equals the number of uses. A rental without a hold must have a tile-pass use of
its renter by the end of its transaction (deferred constraint trigger `rentals_paid`), and a coin rental has
`price_paid > 0` (`rentals_coins_paid`). Since migration 0024 the tile pass must be the renter's
own (`pass_uses.user_id = renter_id`), a deleted pass use gives its pass back (`AFTER DELETE` trigger, so
`used` always equals the uses), and a store grant is either applied or rejected, never both (trigger
`pass_grant_applied_or_rejected` on both tables, serialised per grant by an advisory lock): a grant once
answered `rejected` is never applied by a later delivery.

**Wallet holds** (migration 0023, [Coins](coins-and-rentals.md) §6.1). A coin payment is a hold in the
platform wallet: the rental (with `hold_id`; a deferrable foreign key, checked at commit), its `wallet_holds`
row and a `tiles.wallet.capture` bus message are written in one transaction. `wallet_holds.status` goes `held → captured`, or
`held → lost` when it could not be captured for good: released by the store first, unknown to it, or
every attempt failed (`settled_at` set exactly when settled; a later successful capture, e.g. an admin
replaying the dead delivery, moves `lost → captured`). A hold that could
not be captured for good gets one `wallet_attention` row (unique per hold), open until an admin resolves it.

**Audit log.** `audit_log` is append-only (triggers refuse `UPDATE`, `DELETE`, `TRUNCATE`).

**Baldosa's old ledger** (`accounts`, `transfers`, `postings`, `vouchers`, `voucher_redemptions`,
`rentals.transfer_id`; migrations 0007 and 0012) was dropped by migration 0025 (ADR-0028) after its contents
had moved to the wallet. The migration refuses to run while the ledger holds a transfer newer than the last
`wallet.migrate` audit entry.

**Idempotent actions.** `action_idempotency` stores the result of every UI action per
`(user, action, Idempotency-Key)` for `limits.api.idempotency_ttl_secs` ([API §3](api.md#3-ui-api-server-driven-ui)).
Each claim (and each takeover of a claim abandoned for `limits.api.idempotency_claim_secs`) gets a fresh
`claim_id`; storing the result and releasing the key both match it, so a slow first request whose claim was
taken over can neither overwrite nor delete the newer claim.

## 3. Design notes

- **IDs** are UUIDv7 (time-ordered, index-friendly), generated in Rust (people: by the identity service).
- **No users table** ([ADR-0037](../../docs/adr/0037-no-app-users-tables.md), migration 0028). Every person column
  (`owner_id`, `renter_id`, `user_id`, `actor_id`…) is a plain platform user id from the identity service
  ([Identity](../../identity/docs/identity.md)), with no foreign key. `members` holds what only Baldosa knows
  (the display name chosen here, Baldosa's suspension), written on the member's first request with the
  welcome bonus. `people` is a cache of who people are, kept by identity's events (`tiles.people`) and by the
  person's own writes; a missing row means nothing is known (no avatar). Admins are a platform permission,
  never stored. Sessions, sign-in methods and the sign-in trail live in identity.
- **Timestamps** are `timestamptz`, always UTC.
- **Coins are `bigint` integers.** No fractions, no floats.
- **Tiles have no table.** "Is `(x, y)` free?" = "is there a non-cancelled rental whose period contains now?".
  This keeps growing the world a metadata change only.
- **Listings are separate from rentals** so a member can keep their listing when a rental expires and
  attach it to a new rental later (product Q7).
- **Images are crops of uploads.** One upload (the private original) can yield several images (re-crops);
  each image has its own immutable variants. A listing's images are ordered; **position 0 is the tile**.
  Every published listing must have position 0 (checked by a deferred constraint trigger).
- **Image processing is queued in the `images` table itself** (`status = 'processing'`, claimed with
  `FOR UPDATE SKIP LOCKED`), see [Media pipeline](../../media/docs/media-pipeline.md).
- **Caps** (images per listing, uploads per user, …) come from config, see [Limits](limits.md).
- **Coordinates in `rentals` are canonical** (inside world bounds at insert time). Since the world never
  shrinks and growth does not move existing tiles, they stay valid.
- **Occupancy is rentals (M4, migration 0010).** The publisher reads occupancy only through the
  `public_tiles` view: rentals with `status = 'active'` whose `period` contains `now()` (reads never wait
  for the sweeper), visible listing, active owner, inside the world, ready tile image; `rented_until` is
  the period's end. Writers find the tiles of a listing whatever its visibility through the
  `listing_tiles (x, y, listing_id)` view: rentals in `active` or `grace` that show a listing. The M1
  stand-in `seed_placements` is dropped; `baldosa tiles seed` writes real rentals paid with seeded tile passes.
- **Rentals.** `period = [start, end)` is what was paid; `blocking_period = [start, end + grace)` is
  written by the application with `pricing.grace_days` at rent/renew time (a generated column cannot use
  `timestamptz + interval`, which is not immutable) and must cover `period` (`CHECK`). The `EXCLUDE`
  above refuses overlapping blocking periods per tile (SQLSTATE `23P01` → `tile_taken`). Status:
  `active` (paid; the sweeper flips it at `end`) → `grace` (off the wall, reserved for the renter, who may
  renew) → `expired`; `cancelled` frees the tile at once. A listing is on at most one live rental (partial
  unique index on `listing_id` where `status IN ('active','grace')`), and only on its owner's (trigger).
  `listing_id` is null until the renter sets one up; after expiry it stays as history and the listing is
  **archived** (no live rental), ready to be picked for a new rental. A rental or an extension is paid with a
  wallet hold (`hold_id` for the first payment, `wallet_holds` rows keyed `rent:{user}:{key}` /
  `renew:{user}:{key}`) or a store pass (`pass_uses`, same key namespace); `price_paid` sums the coins of the
  first payment and the renewals (0 for a rental bought with a tile pass).
- **Reports.** `reports (listing_id, reporter_id, reason, status open|resolved, resolved_at, resolved_by)`;
  one open report per member and listing (partial unique index). Hiding a listing resolves its open reports.
- **Images and listings, structurally.** `listing_images.position ≥ 0`, an image appears at most once per
  listing, images must belong to the listing's owner (trigger), and deleting a user cascades to their listings
  and images. `images.upload_id` is null for generated (seed) images and references `uploads` otherwise
  (migration 0011). Ready images always have an accent colour; failed ones a reason. `images.unreferenced_since`
  is maintained by a trigger on `listing_images` (cleanup after 30 days); `images.variants` records whether the
  public variants were withdrawn or purged by moderation ([Media §6.1](../../media/docs/media-pipeline.md#61-moderation)).
- **The world** is one row (`id = 1`) whose bounds contain the origin and never shrink (trigger). It is
  created on first start-up from `[world]` config and grown with `baldosa tiles admin world grow`;
  `world_changes.admin_id` is null for CLI growth.
- **Published projection.** Public read data lives in the R2 bucket as immutable documents generated from these
  tables. Any transaction that changes public content also inserts `publish_jobs` rows (transactional outbox);
  the publisher turns them into bucket objects. See [Published content](published-content.md).
- **Derived values are stored, never recomputed on read**: `images.accent_color`, dimensions, `listings.rev`.
- **Chunk versions** are bumped in the same transaction as the change that affects the chunk
  (`INSERT … ON CONFLICT (cx, cy) DO UPDATE SET version = chunks.version + 1`).
- **No soft-delete columns.** Listings leave the wall reversibly with `listings.moderation = 'hidden'`, a
  member's tiles with `members.suspended_at` (Baldosa's suspension) or `people.status = 'suspended'` (the
  platform's): `public_tiles` shows neither. Deleting a person's content (account deletion or a privacy
  request, admin procedure) deletes their listings, images and rentals by owner id, after queueing
  `unpublish_listing` for their listings (`outbox::user_deleting`,
  [Published content §5.1](published-content.md#51-outbox)); nothing cascades from a person any more. Their
  coins are in the wallet, not here.

## 4. Migrations

- `sqlx migrate` with plain, forward-only SQL files in `tiles/server/migrations/`, named `NNNN_description.sql`.
- Migrations run automatically at server start-up, inside a transaction, before the HTTP listener binds.
- Never edit a migration that has reached production; add a new one.
- **0025 retires Baldosa's ledger** (ADR-0028) and refuses to run on a database whose ledger was not moved to
  the wallet: deploy the release before it, run `baldosa tiles admin migrate-ledger`, then deploy it. Since
  migrations run at start-up, a refused 0025 fails the release's health check and the deploy rolls back. See
  the [Platform runbook](../../platform/docs/runbooks/platform.md) §7.
