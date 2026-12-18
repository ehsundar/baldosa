-- Ads are CMS documents (ADR-0029, docs/22-content-templates.md §9). A listing is now Baldosa's
-- projection of an ad: its id is the CMS document's id, it holds only what the wall needs (title,
-- colour, tile picture, moderation) and it is written by the bus (`cms.document.*`), never edited here.
-- Pictures are uploaded to the CMS; `images` are tile pictures Baldosa renders from the CMS's masters
-- (same id as the CMS's picture).
--
-- Start fresh (decision log): earlier listings, their pictures and uploads are dropped. Rentals stay
-- (paid for); they lose their listing and show an empty tile until their renter attaches an ad. Reports
-- go with their listings. The public bucket is cleaned and republished once at start-up (`warmup`).

UPDATE rentals SET listing_id = NULL WHERE listing_id IS NOT NULL;
DELETE FROM listing_images;
DELETE FROM listings;
DELETE FROM images;
DELETE FROM publish_jobs WHERE kind IN ('listing', 'unpublish_listing', 'purge_image');

ALTER TABLE images DROP CONSTRAINT images_upload_id_fkey;
DROP TABLE uploads;
ALTER TABLE images DROP COLUMN upload_id;

-- The image worker is gone: rendering runs on the bus (tile-images.render, tile-images-sweep).
DROP TRIGGER images_notify ON images;
DROP FUNCTION images_notify();

-- The CMS document version last projected: older events are ignored.
ALTER TABLE listings ADD COLUMN cms_version int NOT NULL DEFAULT 0;
-- The CMS hid the ad (its moderators): `moderation` is 'hidden' while this is set. Baldosa's own
-- moderators still hide and unhide with `moderation` alone.
ALTER TABLE listings ADD COLUMN cms_hidden boolean NOT NULL DEFAULT false;
-- The ad's content (description, link, contact) is the CMS's: these stay empty.
ALTER TABLE listings ALTER COLUMN description SET DEFAULT '';

-- One-off start-up tasks (`warmup`), recorded once done so they never run again.
CREATE TABLE warmups (
    name    text        PRIMARY KEY,
    done_at timestamptz NOT NULL DEFAULT now()
);
