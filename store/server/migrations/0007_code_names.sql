-- Code names (ADR-0038): Baldosa's subscriber id is `tiles` (its grant types `tiles.*`) and its plan is
-- `tiles-passes`. Grant types are written into revisions, order lines and grant events, which are
-- append-only: their guards are set aside for this one rewrite (a rename, not a change of what was sold),
-- and each revision's hash is that of its new source, as the catalogue computes it.
UPDATE subscribers
SET id = 'tiles',
    grant_types = replace(grant_types::text, '"baldosa.', '"tiles.')::jsonb
WHERE id = 'baldosa';

UPDATE plans SET slug = 'tiles-passes' WHERE slug = 'baldosa-tiles';
UPDATE plans SET cms_fragment = 'tiles-passes' WHERE cms_fragment = 'baldosa-tiles';

ALTER TABLE product_revisions DISABLE TRIGGER product_revisions_append_only;
UPDATE product_revisions
SET source = replace(replace(source, '"baldosa.', '"tiles.'), '"baldosa-tiles"', '"tiles-passes"'),
    grants = replace(grants::text, '"baldosa.', '"tiles.')::jsonb
WHERE source LIKE '%"baldosa.%' OR source LIKE '%"baldosa-tiles"%' OR grants::text LIKE '%"baldosa.%';
UPDATE product_revisions SET hash = sha256(convert_to(source, 'UTF8'))
WHERE hash <> sha256(convert_to(source, 'UTF8'));
ALTER TABLE product_revisions ENABLE TRIGGER product_revisions_append_only;

UPDATE order_lines SET grant_type = 'tiles.' || substr(grant_type, length('baldosa.') + 1)
WHERE grant_type LIKE 'baldosa.%';

ALTER TABLE grant_events DISABLE TRIGGER grant_events_append_only;
UPDATE grant_events
SET subscriber = 'tiles',
    payload = replace(payload::text, '"baldosa.', '"tiles.')::jsonb
WHERE subscriber = 'baldosa';
ALTER TABLE grant_events ENABLE TRIGGER grant_events_append_only;

UPDATE wallet_holds SET subscriber = 'tiles' WHERE subscriber = 'baldosa';
UPDATE vouchers SET source = 'tiles' WHERE source = 'baldosa';
