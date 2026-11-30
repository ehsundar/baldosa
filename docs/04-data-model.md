# 04 · Data model

**Summary.** PostgreSQL holds everything except image bytes. Tiles are *not* stored as rows — a tile
is just a coordinate; only rentals and listings are stored. Coins live in a double-entry ledger.
Critical invariants (no negative balance, no double-rented tile, balanced transfers) are enforced by the
database itself, not just by application code.

---

## 1. Entity-relationship diagram

```mermaid
erDiagram
    users ||--o{ sessions : has
    auth_nonces {
        bytea nonce_hash PK "sha256 of a single-use sign-in nonce"
        timestamptz created_at
        timestamptz expires_at
    }
    users ||--|| accounts : "owns (wallet)"
    users ||--o{ rentals : rents
    users ||--o{ images : uploads
    users ||--o{ listings : authors
    rentals }o--o| listings : shows
    listings ||--|{ listing_images : "ordered images (0 = tile)"
    listing_images }o--|| images : uses
    users ||--o{ uploads : requests
    uploads ||--o{ images : "original for (crops)"
    transfers ||--|{ postings : "consists of"
    accounts ||--o{ postings : "debited/credited"
    vouchers ||--o{ voucher_redemptions : "redeemed as"
    users ||--o{ voucher_redemptions : redeems
    voucher_redemptions ||--|| transfers : creates
    rentals ||--|| transfers : "paid by"
    users ||--o{ reports : files
    listings ||--o{ reports : "reported in"

    users {
        uuid id PK
        text google_sub UK "nullable; unique when present"
        text email
        text display_name
        text avatar_url
        text role "member | admin"
        text status "active | suspended"
        timestamptz created_at
    }
    sessions {
        uuid id PK
        uuid user_id FK
        bytea token_hash UK "sha256 of opaque token"
        text client "web | ios"
        timestamptz created_at
        timestamptz expires_at
        timestamptz last_seen_at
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
    accounts {
        uuid id PK
        uuid user_id FK "null for system accounts"
        text kind "member | mint | revenue"
        bigint balance "CHECK >= 0 for member"
    }
    transfers {
        uuid id PK
        text kind "grant | voucher | welcome | rent | refund"
        text idempotency_key UK "namespaced: grant:{actor}:{key}, voucher:{voucher}:{user}, welcome:{user}"
        bytea request_hash "sha256 of the canonical request"
        uuid created_by FK "null for the CLI and the system"
        text memo
        timestamptz created_at
    }
    postings {
        bigint id PK
        uuid transfer_id FK
        uuid account_id FK
        bigint amount "signed; sum per transfer = 0"
    }
    vouchers {
        uuid id PK
        text code UK "normalised: A-Z 0-9 single hyphens"
        bigint amount
        int max_redemptions
        int redeemed_count "maintained by trigger; CHECK <= max_redemptions"
        timestamptz expires_at
        timestamptz disabled_at
        text note "admin-only"
        uuid created_by FK
        text idempotency_key UK "{actor}:{client key} of the create request"
        bytea request_hash "sha256 of the create request's terms (with idempotency_key)"
    }
    voucher_redemptions {
        uuid voucher_id PK
        uuid user_id PK
        uuid transfer_id FK
        text request_key "client Idempotency-Key"
        timestamptz created_at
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
        bigint price_paid "first payment + renewals"
        uuid transfer_id FK "first payment (unique)"
        timestamptz created_at
        timestamptz updated_at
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
        text action "grant | voucher.* | user.suspend | user.reactivate | listing.hide | listing.unhide | report.resolve | world.grow"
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

-- Member wallets can never go negative.
ALTER TABLE accounts ADD CONSTRAINT member_balance_non_negative
  CHECK (kind <> 'member' OR balance >= 0);

-- Every money movement is idempotent.
ALTER TABLE transfers ADD CONSTRAINT transfers_idempotency UNIQUE (idempotency_key);

-- One redemption per user per voucher (composite PK on voucher_redemptions).
```

**Balanced transfers.** Deferred constraint triggers on `transfers` and `postings` check, at commit, that every
transfer has at least two non-zero postings summing to zero. **Balances are maintained by the database**
([ADR-0013](adr/0013-ledger-invariants-in-postgres-and-idempotent-actions.md)): an `AFTER INSERT` trigger on
`postings` adds each amount to its account, and a guard trigger refuses any other change to `accounts.balance`
(accounts start at zero), so balance reads are O(1) while `postings` remains the audit trail. Transfers,
postings, voucher redemptions and the audit log are append-only (triggers refuse `UPDATE`, `DELETE`,
`TRUNCATE`); a posting may only be added in the transaction that created its transfer (a `BEFORE INSERT`
trigger compares the transfer's `created_at` with `now()`, and transfers must be stamped with `now()`), so a
committed transfer can never gain a balanced pair of postings later. `vouchers.redeemed_count` is incremented by a trigger on `voucher_redemptions` and capped by a
`CHECK`. `baldosa admin check-ledger` recomputes everything from postings on one snapshot and exits non-zero
on any mismatch (run it nightly).

**Accounts.** The `mint` and `revenue` accounts are created by the migration with fixed ids
(`…0001`, `…0002`); a member's account is created on their first coin movement, so `/wallet` shows 0 without
one. `accounts.user_id` is `ON DELETE RESTRICT`: a user who ever held coins cannot be hard-deleted (their ledger
rows are kept); deleting such a user needs an anonymisation procedure, not built yet.

**Idempotent actions.** `action_idempotency` stores the result of every UI action per
`(user, action, Idempotency-Key)` for `limits.api.idempotency_ttl_secs` ([API §3](06-api.md#3-ui-api-server-driven-ui)).
Each claim (and each takeover of a claim abandoned for `limits.api.idempotency_claim_secs`) gets a fresh
`claim_id`; storing the result and releasing the key both match it, so a slow first request whose claim was
taken over can neither overwrite nor delete the newer claim.

## 3. Design notes

- **IDs** are UUIDv7 (time-ordered, index-friendly), generated in Rust.
- **`users.google_sub` is nullable, unique when present** (a plain `UNIQUE` constraint, which ignores
  `NULL`s): dev sign-in users and, later, Sign in with Apple users have no Google subject.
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
  `FOR UPDATE SKIP LOCKED`), see [Media pipeline](08-media-pipeline.md).
- **Caps** (images per listing, uploads per user, …) come from config, see [Limits](14-limits.md).
- **Coordinates in `rentals` are canonical** (inside world bounds at insert time). Since the world never
  shrinks and growth does not move existing tiles, they stay valid.
- **Occupancy is rentals (M4, migration 0010).** The publisher reads occupancy only through the
  `public_tiles` view: rentals with `status = 'active'` whose `period` contains `now()` (reads never wait
  for the sweeper), visible listing, active owner, inside the world, ready tile image; `rented_until` is
  the period's end. Writers find the tiles of a listing whatever its visibility through the
  `listing_tiles (x, y, listing_id)` view: rentals in `active` or `grace` that show a listing. The M1
  stand-in `seed_placements` is dropped; `baldosa seed` writes real rentals paid through the ledger.
- **Rentals.** `period = [start, end)` is what was paid; `blocking_period = [start, end + grace)` is
  written by the application with `pricing.grace_days` at rent/renew time (a generated column cannot use
  `timestamptz + interval`, which is not immutable) and must cover `period` (`CHECK`). The `EXCLUDE`
  above refuses overlapping blocking periods per tile (SQLSTATE `23P01` → `tile_taken`). Status:
  `active` (paid; the sweeper flips it at `end`) → `grace` (off the wall, reserved for the renter, who may
  renew) → `expired`; `cancelled` frees the tile at once. A listing is on at most one live rental (partial
  unique index on `listing_id` where `status IN ('active','grace')`), and only on its owner's (trigger).
  `listing_id` is null until the renter sets one up; after expiry it stays as history and the listing is
  **archived** (no live rental), ready to be picked for a new rental. `price_paid` sums the first payment
  (`transfer_id`, unique) and renewals (further `rent` transfers keyed `renew:{user}:{key}`).
- **Reports.** `reports (listing_id, reporter_id, reason, status open|resolved, resolved_at, resolved_by)`;
  one open report per member and listing (partial unique index). Hiding a listing resolves its open reports.
- **Images and listings, structurally.** `listing_images.position ≥ 0`, an image appears at most once per
  listing, images must belong to the listing's owner (trigger), and deleting a user cascades to their listings
  and images. `images.upload_id` is null for generated (seed) images and references `uploads` otherwise
  (migration 0011). Ready images always have an accent colour; failed ones a reason. `images.unreferenced_since`
  is maintained by a trigger on `listing_images` (cleanup after 30 days); `images.variants` records whether the
  public variants were withdrawn or purged by moderation ([Media §6.1](08-media-pipeline.md#61-moderation)).
- **The world** is one row (`id = 1`) whose bounds contain the origin and never shrink (trigger). It is
  created on first start-up from `[world]` config and grown with `baldosa admin world grow`;
  `world_changes.admin_id` is null for CLI growth.
- **Published projection.** Public read data lives in the R2 bucket as immutable documents generated from these
  tables. Any transaction that changes public content also inserts `publish_jobs` rows (transactional outbox);
  the publisher turns them into bucket objects. See [Published content](13-published-content.md).
- **Derived values are stored, never recomputed on read**: `images.accent_color`, dimensions, `listings.rev`.
- **Chunk versions** are bumped in the same transaction as the change that affects the chunk
  (`INSERT … ON CONFLICT (cx, cy) DO UPDATE SET version = chunks.version + 1`).
- **No soft-delete columns.** Listings leave the wall reversibly with `listings.moderation = 'hidden'`, users
  with `users.status = 'suspended'`. Deleting a user (account deletion or a privacy request, admin
  procedure) is a hard delete that cascades to their sessions, listings, images and rentals; the same
  transaction first queues `unpublish_listing` for their listings (`outbox::user_deleting`,
  [Published content §5.1](13-published-content.md#51-outbox)). Ledger rows (M3) are never deleted, so the
  hard delete is refused for users with a coin account (see Accounts above).

## 4. Migrations

- `sqlx migrate` with plain, forward-only SQL files in `server/migrations/`, named `NNNN_description.sql`.
- Migrations run automatically at server start-up, inside a transaction, before the HTTP listener binds.
- Never edit a migration that has reached production; add a new one.
