-- Pictures in a page's text keep their own shape (cms/docs/cms.md §3): `square` pictures are the ones apps
-- use as tiles, with a master; `original` ones are only scaled to a few widths and have no master.
ALTER TABLE images ADD COLUMN shape text NOT NULL DEFAULT 'square' CHECK (shape IN ('square', 'original'));
ALTER TABLE images DROP CONSTRAINT images_ready_has_master;
ALTER TABLE images ADD CONSTRAINT images_ready_has_master
    CHECK (status <> 'ready'
        OR (accent_color IS NOT NULL AND (shape = 'original' OR master_sha256 IS NOT NULL)));
