-- The image worker's claim fence (docs/08-media-pipeline.md §2.4). Every claim draws a fresh
-- claim_id; finishing, failing or retrying an image re-checks it under the row lock, so a worker whose
-- lease expired (or whose image was purged and queued again meanwhile) can never write a result.
-- `attempts` is only the retry budget now: republishing a purged image resets it without reopening an
-- old claim.
ALTER TABLE images ADD COLUMN claim_id uuid;
