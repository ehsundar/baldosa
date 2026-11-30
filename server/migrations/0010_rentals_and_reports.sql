-- Rentals and reports (docs/04-data-model.md, docs/05-coins-and-rentals.md §6). Replaces the M1
-- development stand-in `seed_placements`: the wall now shows active rentals.
--
-- The database holds the rental invariants itself:
--   * no two non-cancelled rentals of a tile overlap in time, including the renewal grace window
--     (EXCLUDE on blocking_period = [start, end + grace));
--   * a listing is shown on at most one live tile, and only by its owner;
--   * every rental is paid by exactly one `rent` transfer (the first payment; renewals are further
--     `rent` transfers, summed in price_paid).
-- Caps (durations, active rentals per user, paid-ahead period) come from config and are checked by
-- baldosa_core::rentals in the application.

CREATE EXTENSION IF NOT EXISTS btree_gist;

CREATE TABLE rentals (
    id              uuid        PRIMARY KEY,
    -- Canonical coordinates (inside the world at insert time; the world never shrinks).
    x               int         NOT NULL,
    y               int         NOT NULL,
    -- Renters always hold a coin account (they paid), so in practice users with rentals are never
    -- hard-deleted (accounts are ON DELETE RESTRICT); CASCADE documents the intent.
    renter_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- The listing shown on the tile; null until the renter sets one up. Kept after expiry as history:
    -- a listing without a live rental is "archived" and may be attached to a new rental.
    listing_id      uuid        REFERENCES listings (id) ON DELETE SET NULL,
    -- Paid period [start, end).
    period          tstzrange   NOT NULL,
    -- period plus the grace window, [start, end + grace): what blocks the tile for everybody else.
    -- Written by the application with `pricing.grace_days` at rental / renewal time.
    blocking_period tstzrange   NOT NULL,
    -- active: paid (the sweeper flips it once the period ends); grace: ended, reserved for the
    -- renter; expired: over; cancelled: ended by an admin (frees the tile at once).
    status          text        NOT NULL DEFAULT 'active'
                                CHECK (status IN ('active', 'grace', 'expired', 'cancelled')),
    -- Coins paid so far (first payment plus renewals).
    price_paid      bigint      NOT NULL CHECK (price_paid > 0),
    -- The first payment.
    transfer_id     uuid        NOT NULL UNIQUE REFERENCES transfers (id) ON DELETE RESTRICT,
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT rentals_period_bounded CHECK (
        NOT isempty(period) AND lower_inc(period) AND NOT upper_inc(period)
        AND NOT lower_inf(period) AND NOT upper_inf(period)
    ),
    CONSTRAINT rentals_blocking_covers_period CHECK (
        NOT isempty(blocking_period) AND lower_inc(blocking_period) AND NOT upper_inc(blocking_period)
        AND lower(blocking_period) = lower(period) AND upper(blocking_period) >= upper(period)
    )
);

-- No two live rentals of a tile overlap, grace window included (docs/04-data-model.md §2).
ALTER TABLE rentals ADD CONSTRAINT rentals_no_overlap
    EXCLUDE USING gist (x WITH =, y WITH =, blocking_period WITH &&)
    WHERE (status <> 'cancelled');

-- A listing is on at most one live rental (one tile per listing until multi-tile listings, M6).
CREATE UNIQUE INDEX rentals_one_live_per_listing ON rentals (listing_id)
    WHERE status IN ('active', 'grace') AND listing_id IS NOT NULL;

-- "My tiles", the active-rentals cap, and the sweeper.
CREATE INDEX rentals_renter_id_idx ON rentals (renter_id, created_at);
CREATE INDEX rentals_live_end_idx ON rentals (upper(blocking_period)) WHERE status IN ('active', 'grace');

-- A rental shows only its renter's listings.
CREATE FUNCTION rentals_listing_of_renter() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.listing_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM listings WHERE id = NEW.listing_id AND owner_id = NEW.renter_id
    ) THEN
        RAISE EXCEPTION 'listing % does not belong to the renter of rental %', NEW.listing_id, NEW.id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'rentals_listing_of_renter';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER rentals_listing_of_renter
    BEFORE INSERT OR UPDATE OF listing_id, renter_id ON rentals
    FOR EACH ROW EXECUTE FUNCTION rentals_listing_of_renter();

-- Occupancy moves from seed_placements to rentals. Same columns, so the publisher is unchanged.
DROP VIEW listing_tiles;
DROP VIEW public_tiles;
DROP TABLE seed_placements;

-- What the public wall shows: one row per occupied tile (docs/13-published-content.md §3).
-- A tile is shown while its rental is active and paid (`now()` inside the period: reads never rely on
-- the sweeper), its listing is visible, its owner active, it lies inside the world, and its tile image
-- (position 0) is ready. `image_ids` lists the ready images in position order.
CREATE VIEW public_tiles AS
SELECT
    r.x,
    r.y,
    l.id                                      AS listing_id,
    l.rev,
    l.published_rev,
    l.title,
    l.description,
    l.link_url,
    l.contact,
    COALESCE(l.accent_color, i0.accent_color) AS accent,
    i0.id                                     AS tile_image_id,
    ARRAY(
        SELECT li.image_id
        FROM listing_images li
        JOIN images i ON i.id = li.image_id AND i.status = 'ready'
        WHERE li.listing_id = l.id
        ORDER BY li.position
    )                                         AS image_ids,
    u.display_name                            AS owner_display_name,
    u.avatar_url                              AS owner_avatar_url,
    upper(r.period)                           AS rented_until
FROM rentals r
JOIN world w            ON r.x BETWEEN w.min_x AND w.max_x AND r.y BETWEEN w.min_y AND w.max_y
JOIN listings l         ON l.id = r.listing_id AND l.moderation = 'visible'
JOIN users u            ON u.id = l.owner_id AND u.status = 'active'
JOIN listing_images li0 ON li0.listing_id = l.id AND li0.position = 0
JOIN images i0          ON i0.id = li0.image_id AND i0.status = 'ready'
WHERE r.status = 'active' AND r.period @> now();

-- Where each listing is placed, whatever its visibility (docs/13-published-content.md §5.1): live
-- rentals (paid or in their grace window) with a listing. Writers use it to find the chunks a change
-- touches; the sweeper republishes a listing while its rental is in `grace`, so the chunk it leaves
-- is bumped too.
CREATE VIEW listing_tiles AS
SELECT r.x, r.y, r.listing_id
FROM rentals r
WHERE r.status IN ('active', 'grace') AND r.listing_id IS NOT NULL;

-- Member reports about a listing (docs/06-api.md §3.2 `listing.report`), worked through in
-- /admin/reports.
CREATE TABLE reports (
    id          uuid        PRIMARY KEY,
    listing_id  uuid        NOT NULL REFERENCES listings (id) ON DELETE CASCADE,
    reporter_id uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Length cap from limits.text.report_reason_max (application).
    reason      text        NOT NULL CHECK (length(btrim(reason)) >= 1),
    status      text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'resolved')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    resolved_by uuid        REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT reports_resolved_has_time CHECK ((status = 'resolved') = (resolved_at IS NOT NULL))
);

-- One open report per member and listing (a repeat is answered "already reported").
CREATE UNIQUE INDEX reports_one_open_per_reporter ON reports (listing_id, reporter_id)
    WHERE status = 'open';
-- The admin queue: open reports, oldest first, paginated by id (UUIDv7, time-ordered).
CREATE INDEX reports_open_idx ON reports (id) WHERE status = 'open';
CREATE INDEX reports_listing_id_idx ON reports (listing_id);
