-- Images, listings and their ordered images (docs/04-data-model.md, docs/08-media-pipeline.md).
-- Text and count caps are config-driven (docs/14-limits.md) and enforced by the application; the
-- database enforces structure: formats, ownership, "position 0 is the tile", and status consistency.

-- A square image with immutable public variants at baldosa-public/i/{id}/{64,256,1024}.webp.
CREATE TABLE images (
    id              uuid        PRIMARY KEY,
    owner_id        uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- The private original it was cropped from. The `uploads` table (and this column's foreign key)
    -- arrives with uploads in M4; generated images (seed) have no upload.
    upload_id       uuid,
    -- {x, y, size} in the oriented original's pixel space; null when there was no crop (or no original).
    crop            jsonb,
    status          text        NOT NULL DEFAULT 'processing'
                                CHECK (status IN ('processing', 'ready', 'failed')),
    failure_reason  text,
    original_width  int         CHECK (original_width > 0),
    original_height int         CHECK (original_height > 0),
    sha256          bytea       CHECK (octet_length(sha256) = 32),
    accent_color    text        CHECK (accent_color ~ '^#[0-9A-F]{6}$'),
    created_at      timestamptz NOT NULL DEFAULT now(),
    ready_at        timestamptz,
    -- Ready images always carry their derived values; failed ones say why.
    CONSTRAINT images_ready_has_accent
        CHECK (status <> 'ready' OR (accent_color IS NOT NULL AND ready_at IS NOT NULL)),
    CONSTRAINT images_failed_has_reason
        CHECK (status <> 'failed' OR failure_reason IS NOT NULL)
);

CREATE INDEX images_owner_id_idx ON images (owner_id);
-- The image worker's queue (docs/08-media-pipeline.md §2.2).
CREATE INDEX images_processing_idx ON images (created_at) WHERE status = 'processing';

CREATE TABLE listings (
    id           uuid        PRIMARY KEY,
    owner_id     uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    title        text        NOT NULL CHECK (length(title) >= 1),
    description  text        NOT NULL DEFAULT '',
    link_url     text        CHECK (link_url ~ '^https://'),
    contact      text,
    -- Owner's override of the tile colour; null = the accent colour of the position-0 image.
    accent_color text        CHECK (accent_color ~ '^#[0-9A-F]{6}$'),
    moderation   text        NOT NULL DEFAULT 'visible' CHECK (moderation IN ('visible', 'hidden')),
    -- Bumped on every change; part of the published key l/{id}/r{rev}.json.
    rev          int         NOT NULL DEFAULT 1 CHECK (rev >= 1),
    -- Written by the publisher once l/{id}/r{rev}.json is stored.
    published_rev int        CHECK (published_rev >= 1 AND published_rev <= rev),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX listings_owner_id_idx ON listings (owner_id);

-- Ordered images of a listing: position 0 is the tile image, 1..N are detail images (N from config).
CREATE TABLE listing_images (
    listing_id uuid NOT NULL REFERENCES listings (id) ON DELETE CASCADE,
    position   int  NOT NULL CHECK (position >= 0),
    -- Cascade so deleting a user (listings and images together) works; deleting a listing's tile
    -- image on its own is still refused by the deferred `listing_has_tile_image` check.
    image_id   uuid NOT NULL REFERENCES images (id) ON DELETE CASCADE,
    PRIMARY KEY (listing_id, position),
    UNIQUE (listing_id, image_id)
);

CREATE INDEX listing_images_image_id_idx ON listing_images (image_id);

-- Images belong to the uploader and can only be attached to their own listings.
CREATE FUNCTION listing_images_same_owner() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM listings l JOIN images i ON i.owner_id = l.owner_id
        WHERE l.id = NEW.listing_id AND i.id = NEW.image_id
    ) THEN
        RAISE EXCEPTION 'image % does not belong to the owner of listing %', NEW.image_id, NEW.listing_id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'listing_images_same_owner';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER listing_images_same_owner
    BEFORE INSERT OR UPDATE ON listing_images
    FOR EACH ROW EXECUTE FUNCTION listing_images_same_owner();

-- Every listing has a tile image (position 0) at commit time. Deferred, so a listing and its images
-- can be written in any order inside one transaction.
CREATE FUNCTION listing_has_tile_image() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    lid uuid;
BEGIN
    IF TG_TABLE_NAME = 'listings' THEN
        lid := NEW.id;
    ELSIF TG_OP = 'DELETE' THEN
        lid := OLD.listing_id;
    ELSE
        lid := NEW.listing_id;
    END IF;
    IF EXISTS (SELECT 1 FROM listings WHERE id = lid)
       AND NOT EXISTS (SELECT 1 FROM listing_images WHERE listing_id = lid AND position = 0) THEN
        RAISE EXCEPTION 'listing % has no tile image (position 0)', lid
            USING ERRCODE = 'check_violation', CONSTRAINT = 'listing_has_tile_image';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER listing_has_tile_image
    AFTER INSERT OR UPDATE ON listings
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION listing_has_tile_image();

CREATE CONSTRAINT TRIGGER listing_images_keep_tile_image
    AFTER UPDATE OR DELETE ON listing_images
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION listing_has_tile_image();

-- Development stand-in for rentals until M4: which listing is shown on which tile.
-- Only `baldosa tiles seed` writes here. M4 replaces it with `rentals` (and drops this table); the publisher's
-- occupancy query is the only reader. Coordinates are canonical (inside world bounds at insert time).
CREATE TABLE seed_placements (
    x          int  NOT NULL,
    y          int  NOT NULL,
    listing_id uuid NOT NULL UNIQUE REFERENCES listings (id) ON DELETE CASCADE,
    PRIMARY KEY (x, y)
);
