-- Transactional outbox for the publisher (docs/13-published-content.md §5).
-- Writers insert jobs in the same transaction as the change; the publisher claims them with
-- FOR UPDATE SKIP LOCKED, coalesces duplicates, writes bucket objects and deletes the jobs.

CREATE TABLE publish_jobs (
    id         bigserial   PRIMARY KEY,
    kind       text        NOT NULL CHECK (kind IN ('world', 'chunk', 'listing', 'unpublish_listing')),
    -- world: ''; chunk: 'cx,cy' (e.g. '0,-1'); listing / unpublish_listing: the listing uuid.
    key        text        NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    attempts   int         NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    last_error text,
    -- Not claimed before this time: retry back-off after a failure.
    run_after  timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT publish_jobs_key_format CHECK (
        (kind = 'world' AND key = '')
        OR (kind = 'chunk' AND key ~ '^-?[0-9]+,-?[0-9]+$')
        OR (kind IN ('listing', 'unpublish_listing')
            AND key ~ '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$')
    )
);

CREATE INDEX publish_jobs_run_after_idx ON publish_jobs (run_after, id);

-- Wakes the publisher (LISTEN publish_jobs) as soon as the inserting transaction commits.
CREATE FUNCTION publish_jobs_notify() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('publish_jobs', '');
    RETURN NULL;
END;
$$;

CREATE TRIGGER publish_jobs_notify
    AFTER INSERT ON publish_jobs
    FOR EACH STATEMENT EXECUTE FUNCTION publish_jobs_notify();
