-- Direct uploads, the image worker's queue and image lifecycle (docs/08-media-pipeline.md,
-- docs/04-data-model.md, ADR-0012). Caps are config-driven (docs/14-limits.md) and enforced by the API.

-- An upload slot: a presigned PUT to baldosa-private/incoming/{id}; on completion the original stays
-- there until the worker moves it to originals/{id}.
CREATE TABLE uploads (
    id             uuid        PRIMARY KEY,
    owner_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    object_key     text        NOT NULL,
    content_type   text        NOT NULL CHECK (content_type IN ('image/jpeg', 'image/png', 'image/webp')),
    declared_bytes bigint      NOT NULL CHECK (declared_bytes > 0),
    -- From HEAD on complete.
    actual_bytes   bigint      CHECK (actual_bytes > 0),
    -- pending: slot issued; completed: original received and at least one image made from it;
    -- expired: unusable (rejected on complete or past its time), its bytes deleted.
    status         text        NOT NULL DEFAULT 'pending'
                               CHECK (status IN ('pending', 'completed', 'expired')),
    expires_at     timestamptz NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    completed_at   timestamptz,
    CONSTRAINT uploads_object_key_format
        CHECK (object_key IN ('incoming/' || id::text, 'originals/' || id::text)),
    CONSTRAINT uploads_completed_has_size
        CHECK (status <> 'completed' OR (actual_bytes IS NOT NULL AND completed_at IS NOT NULL))
);

-- Per-user caps (pending slots, uploads per day, stored bytes) and the cleanup of abandoned slots.
CREATE INDEX uploads_owner_created_idx ON uploads (owner_id, created_at);
CREATE INDEX uploads_pending_expires_idx ON uploads (expires_at) WHERE status <> 'completed';

-- NO ACTION (checked at the end of the statement), so deleting a user cascades to both tables.
ALTER TABLE images
    ADD CONSTRAINT images_upload_id_fkey FOREIGN KEY (upload_id) REFERENCES uploads (id);
CREATE INDEX images_upload_id_idx ON images (upload_id);

ALTER TABLE images
    -- Worker claims: attempts so far, not claimed again before run_after (lease or retry back-off).
    ADD COLUMN attempts   int         NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    ADD COLUMN run_after  timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN last_error text,
    -- Public variants: live; withdrawn (moderation: queued for deletion, purge_image job);
    -- purged (deleted; regenerated from the original if the image returns to the wall).
    ADD COLUMN variants   text        NOT NULL DEFAULT 'live'
                                      CHECK (variants IN ('live', 'withdrawn', 'purged')),
    -- When the last listing stopped using the image (creation time if never used); null while used.
    -- Cleanup deletes images unreferenced for limits/media retention days.
    ADD COLUMN unreferenced_since timestamptz DEFAULT now(),
    ADD CONSTRAINT images_crop_format CHECK (
        crop IS NULL OR (
            jsonb_typeof(crop -> 'x') = 'number' AND jsonb_typeof(crop -> 'y') = 'number'
            AND jsonb_typeof(crop -> 'size') = 'number'
            AND (crop ->> 'x')::numeric >= 0 AND (crop ->> 'y')::numeric >= 0
            AND (crop ->> 'size')::numeric > 0
        )
    );

UPDATE images i SET unreferenced_since = NULL
WHERE EXISTS (SELECT 1 FROM listing_images li WHERE li.image_id = i.id);

DROP INDEX images_processing_idx;
CREATE INDEX images_processing_idx ON images (run_after) WHERE status = 'processing';
CREATE INDEX images_unreferenced_idx ON images (unreferenced_since) WHERE unreferenced_since IS NOT NULL;

-- Keeps images.unreferenced_since in step with listing_images.
CREATE FUNCTION images_track_references() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP IN ('INSERT', 'UPDATE') THEN
        UPDATE images SET unreferenced_since = NULL
        WHERE id = NEW.image_id AND unreferenced_since IS NOT NULL;
    END IF;
    IF TG_OP IN ('DELETE', 'UPDATE') THEN
        UPDATE images SET unreferenced_since = now()
        WHERE id = OLD.image_id AND unreferenced_since IS NULL
          AND NOT EXISTS (SELECT 1 FROM listing_images WHERE image_id = OLD.image_id);
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER images_track_references
    AFTER INSERT OR UPDATE OR DELETE ON listing_images
    FOR EACH ROW EXECUTE FUNCTION images_track_references();

-- Wakes the image worker (LISTEN image_jobs) when an image is queued.
CREATE FUNCTION images_notify() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('image_jobs', '');
    RETURN NULL;
END;
$$;

CREATE TRIGGER images_notify
    AFTER INSERT OR UPDATE OF status ON images
    FOR EACH ROW WHEN (NEW.status = 'processing')
    EXECUTE FUNCTION images_notify();

-- New publish job: delete i/{image}/ from the public bucket (moderation, user deletion).
ALTER TABLE publish_jobs DROP CONSTRAINT publish_jobs_kind_check;
ALTER TABLE publish_jobs ADD CONSTRAINT publish_jobs_kind_check
    CHECK (kind IN ('world', 'chunk', 'listing', 'unpublish_listing', 'purge_image'));
ALTER TABLE publish_jobs DROP CONSTRAINT publish_jobs_key_format;
ALTER TABLE publish_jobs ADD CONSTRAINT publish_jobs_key_format CHECK (
    (kind = 'world' AND key = '')
    OR (kind = 'chunk' AND key ~ '^-?[0-9]+,-?[0-9]+$')
    OR (kind IN ('listing', 'unpublish_listing', 'purge_image')
        AND key ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$')
);
