-- The bus (docs/21-bus.md, ADR-0027): pub/sub, retries, dead letters and schedules in the app's own
-- database, schema `bus`. Applied by `bus::migrate`, which records versions in `bus.schema_version`.

CREATE SCHEMA IF NOT EXISTS bus;

-- `*` matches one segment, `#` (last only) the rest, including nothing: `grant.*` matches `grant.issued`,
-- `order.#` matches `order`, `order.paid` and `order.paid.late`.
CREATE FUNCTION bus.topic_matches(pattern text, topic text) RETURNS boolean
LANGUAGE plpgsql IMMUTABLE STRICT PARALLEL SAFE AS $$
DECLARE
    p text[] := string_to_array(pattern, '.');
    t text[] := string_to_array(topic, '.');
    i int;
BEGIN
    FOR i IN 1 .. coalesce(array_length(p, 1), 0) LOOP
        IF p[i] = '#' THEN
            RETURN true;
        END IF;
        IF i > coalesce(array_length(t, 1), 0) THEN
            RETURN false;
        END IF;
        IF p[i] <> '*' AND p[i] <> t[i] THEN
            RETURN false;
        END IF;
    END LOOP;
    RETURN coalesce(array_length(p, 1), 0) = coalesce(array_length(t, 1), 0);
END
$$;

CREATE TABLE bus.messages (
    id             uuid PRIMARY KEY,
    topic          text NOT NULL,
    key            text,
    payload        jsonb NOT NULL,
    headers        jsonb NOT NULL DEFAULT '{}',
    -- A second publish with the same dedup key (within retention) is a no-op.
    dedup_key      text UNIQUE,
    correlation_id uuid NOT NULL,
    causation_id   uuid,
    published_at   timestamptz NOT NULL DEFAULT now(),
    available_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX messages_topic ON bus.messages (topic, published_at DESC);
CREATE INDEX messages_correlation ON bus.messages (correlation_id, published_at);
CREATE INDEX messages_key ON bus.messages (key, published_at DESC) WHERE key IS NOT NULL;
CREATE INDEX messages_published ON bus.messages (published_at DESC);

CREATE TABLE bus.subscriptions (
    name          text PRIMARY KEY,
    pattern       text NOT NULL,
    retry_base_ms bigint NOT NULL CHECK (retry_base_ms > 0),
    retry_max_ms  bigint NOT NULL CHECK (retry_max_ms >= retry_base_ms),
    max_attempts  int NOT NULL CHECK (max_attempts > 0),
    status        text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'paused', 'retired')),
    updated_at    timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE bus.deliveries (
    id              bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    message_id      uuid NOT NULL REFERENCES bus.messages (id) ON DELETE CASCADE,
    subscription    text NOT NULL REFERENCES bus.subscriptions (name) ON DELETE CASCADE,
    key             text,
    status          text NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending', 'running', 'done', 'failed', 'dead', 'skipped')),
    attempts        int NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL DEFAULT now(),
    locked_until    timestamptz,
    locked_by       text,
    result          jsonb,
    last_error      text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    finished_at     timestamptz
);
-- Claiming: due work in order.
CREATE INDEX deliveries_due ON bus.deliveries (next_attempt_at, id) WHERE status IN ('pending', 'failed');
-- Ordering by key: is an earlier delivery of this key unfinished?
CREATE INDEX deliveries_key ON bus.deliveries (subscription, key, id)
    WHERE key IS NOT NULL AND status NOT IN ('done', 'skipped');
CREATE INDEX deliveries_message ON bus.deliveries (message_id);
CREATE INDEX deliveries_status ON bus.deliveries (subscription, status, id DESC);
CREATE INDEX deliveries_running ON bus.deliveries (locked_until) WHERE status = 'running';

CREATE TABLE bus.attempts (
    delivery_id bigint NOT NULL REFERENCES bus.deliveries (id) ON DELETE CASCADE,
    n           int NOT NULL,
    started_at  timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    -- NULL while running; `done`, `skipped`, `retry`, `fatal`, `timeout`, `panic`, `lease_expired`, `lost`.
    outcome     text,
    error       text,
    worker      text NOT NULL,
    PRIMARY KEY (delivery_id, n)
);

CREATE TABLE bus.schedules (
    name        text PRIMARY KEY,
    topic       text NOT NULL,
    payload     jsonb NOT NULL DEFAULT '{}',
    every_secs  bigint CHECK (every_secs > 0),
    -- `Once::at`: fired once, then `next_run_at` is NULL.
    run_at      timestamptz,
    next_run_at timestamptz,
    last_run_at timestamptz,
    paused      boolean NOT NULL DEFAULT false,
    -- `code` schedules are declared at start-up (and removed when no longer declared); `runtime` ones by
    -- `bus::schedules::*`.
    source      text NOT NULL CHECK (source IN ('code', 'runtime')),
    updated_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((every_secs IS NULL) <> (run_at IS NULL))
);
CREATE INDEX schedules_due ON bus.schedules (next_run_at) WHERE NOT paused AND next_run_at IS NOT NULL;

-- What people did by hand: replays, skips, pauses. Kept with the bus's retention.
CREATE TABLE bus.admin_log (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at          timestamptz NOT NULL DEFAULT now(),
    actor       text NOT NULL,
    action      text NOT NULL,
    target      text NOT NULL,
    note        text
);
CREATE INDEX admin_log_at ON bus.admin_log (at DESC);

-- Wake the workers when deliveries are committed (one notification per statement; Postgres folds
-- duplicates within a transaction).
CREATE FUNCTION bus.notify_deliveries() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('bus', '');
    RETURN NULL;
END
$$;
CREATE TRIGGER deliveries_notify AFTER INSERT ON bus.deliveries
    FOR EACH STATEMENT EXECUTE FUNCTION bus.notify_deliveries();

-- One story end to end: `SELECT * FROM bus.timeline WHERE correlation_id = '…'`.
CREATE VIEW bus.timeline AS
SELECT m.correlation_id,
       coalesce(a.started_at, d.created_at, m.published_at) AS at,
       m.id          AS message_id,
       m.topic,
       m.key,
       m.causation_id,
       m.published_at,
       d.id          AS delivery_id,
       d.subscription,
       d.status      AS delivery_status,
       a.n           AS attempt,
       a.outcome,
       a.error,
       a.finished_at AS attempt_finished_at,
       a.worker
FROM bus.messages m
LEFT JOIN bus.deliveries d ON d.message_id = m.id
LEFT JOIN bus.attempts a ON a.delivery_id = d.id;
