-- Publishing and tile-picture renders run on the one bus (ADR-0041): changes publish tiles.publish.*
-- messages in their own transaction and the tiles.publisher subscription writes the public bucket;
-- renders are asked for with tiles.tile-images.render when a picture is new or comes back. The
-- publisher's own outbox, its wake-up trigger and the pictures' lease and retry columns go.
-- Whatever was still queued is not carried over: after this release, `baldosa tiles admin publish
-- --all` rebuilds the bucket from the database.

DROP TABLE publish_jobs;
DROP FUNCTION publish_jobs_notify();

DROP INDEX images_processing_idx;
ALTER TABLE images
    DROP COLUMN attempts,
    DROP COLUMN run_after,
    DROP COLUMN claim_id;
CREATE INDEX images_processing_idx ON images (created_at) WHERE status = 'processing';
