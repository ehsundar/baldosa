-- Idempotent UI actions (docs/12-server-driven-ui.md §4.3, docs/06-api.md §3): every `call` / `submit`
-- carries an Idempotency-Key. The first request with a key claims it (result null while it runs) and
-- stores its ActionResult; a retry with the same key and the same body gets the stored result, a reuse
-- with a different body is refused. Rows expire after `limits.api.idempotency_ttl_secs` and are swept.
-- Coin movements keep their own unique `transfers.idempotency_key` as defence in depth.

CREATE TABLE action_idempotency (
    user_id      uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    action_id    text        NOT NULL,
    key          text        NOT NULL CHECK (length(key) >= 1),
    -- SHA-256 of the action id and the canonical JSON body.
    request_hash bytea       NOT NULL CHECK (octet_length(request_hash) = 32),
    -- The ActionResult; null while the first request is still running.
    result       jsonb,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, action_id, key)
);

-- The sweeper deletes expired rows oldest first.
CREATE INDEX action_idempotency_created_at_idx ON action_idempotency (created_at);
