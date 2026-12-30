-- Stats (stats/docs/stats.md, ADR-0064). Counts and the few facts they are made of; never who did what.

-- How often something happened, per UTC day: `tiles.wall_opened`, `tiles.tile_opened`, `people.new`, …
CREATE TABLE daily (
    metric text   NOT NULL,
    day    date   NOT NULL,
    count  bigint NOT NULL CHECK (count > 0),
    PRIMARY KEY (metric, day)
);

-- How often each listing's tile was opened and its link followed, since it was made.
CREATE TABLE listing_counts (
    listing_id uuid   NOT NULL,
    metric     text   NOT NULL,
    count      bigint NOT NULL CHECK (count > 0),
    PRIMARY KEY (listing_id, metric)
);

-- What the bus said about each rental (`tiles.rental.*`): enough to count tiles going up and coming down, and
-- who stayed after their first month. `renter_id` and `listing_id` are ids of other apps.
CREATE TABLE rentals (
    id         uuid        PRIMARY KEY,
    renter_id  uuid        NOT NULL,
    listing_id uuid,
    started_at timestamptz NOT NULL,
    until      timestamptz NOT NULL,
    -- When its picture came down; empty while it is up.
    ended_at   timestamptz
);
CREATE INDEX rentals_renter_idx ON rentals (renter_id, started_at);
CREATE INDEX rentals_listing_idx ON rentals (listing_id) WHERE listing_id IS NOT NULL;
CREATE INDEX rentals_started_idx ON rentals (started_at);
CREATE INDEX rentals_ended_idx ON rentals (ended_at) WHERE ended_at IS NOT NULL;

-- The wall as it was last measured (`tiles.wall.measured`).
CREATE TABLE wall (
    one         boolean     PRIMARY KEY DEFAULT true CHECK (one),
    tiles       bigint      NOT NULL CHECK (tiles > 0),
    lit         bigint      NOT NULL CHECK (lit >= 0),
    measured_at timestamptz NOT NULL
);
