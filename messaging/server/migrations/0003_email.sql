-- Step 4, email (docs/23-messaging.md §5, §6, §10): suppressed addresses and the provider's events.

-- Addresses that must not be emailed again: a hard bounce, a complaint, a permanent rejection, or an
-- admin. Hashed like dispatches.address_hash (SHA-256 of the normalised address), so erasing a person
-- keeps the suppression without the address. Lifting keeps the row (who and when) for the record.
CREATE TABLE suppressions (
    id             bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    channel        text        NOT NULL,
    address_hash   bytea       NOT NULL,
    address_masked text        NOT NULL,                     -- a•••@gmail.com, for the admin
    reason         text        NOT NULL,                     -- bounced, complained, rejected, admin
    detail         text,
    provider_event text,                                     -- the provider's event id, when one caused it
    created_at     timestamptz NOT NULL DEFAULT now(),
    lifted_by      uuid,
    lifted_note    text,
    lifted_at      timestamptz
);
-- At most one suppression in force per address.
CREATE UNIQUE INDEX suppressions_active ON suppressions (channel, address_hash) WHERE lifted_at IS NULL;
CREATE INDEX suppressions_recent ON suppressions (created_at DESC);

-- Provider webhooks as received (verified), once per provider event id; pruned after
-- limits.messaging.provider_events_days.
CREATE TABLE provider_events (
    connector   text        NOT NULL,
    event_id    text        NOT NULL,
    kind        text        NOT NULL,                        -- the provider's type (email.delivered)
    dispatch_id uuid        REFERENCES dispatches (id) ON DELETE SET NULL,
    payload     jsonb       NOT NULL,
    received_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (connector, event_id)
);
CREATE INDEX provider_events_dispatch ON provider_events (dispatch_id) WHERE dispatch_id IS NOT NULL;
CREATE INDEX provider_events_recent ON provider_events (received_at);

-- Webhooks find their dispatch by the provider's id.
CREATE INDEX dispatches_provider ON dispatches (connector, provider_id) WHERE provider_id IS NOT NULL;
