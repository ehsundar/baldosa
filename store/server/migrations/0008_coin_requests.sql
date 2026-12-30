-- "Ask for coins" (ADR-0066, store/docs/store.md §7): a member says what they would put up, a person reads it
-- and gives coins or not. One open request per person; the answer goes to them as a message.
CREATE TABLE coin_requests (
    id          uuid        PRIMARY KEY,
    user_id     uuid        NOT NULL,
    -- The app they asked in, whose gateway mount shows the screen.
    app         text        NOT NULL,
    reason      text        NOT NULL CHECK (reason <> ''),
    status      text        NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'given', 'declined')),
    -- Coins given, and the ledger's transfer that gave them.
    amount      bigint      CHECK (amount > 0),
    transfer_id uuid        UNIQUE REFERENCES wallet_transfers ON DELETE RESTRICT,
    -- A line to the person, sent with the answer.
    answer      text        CHECK (answer <> ''),
    answered_by uuid,
    answered_at timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK ((status = 'open') = (answered_at IS NULL)),
    CHECK ((status = 'given') = (amount IS NOT NULL AND transfer_id IS NOT NULL))
);
CREATE UNIQUE INDEX coin_requests_one_open ON coin_requests (user_id) WHERE status = 'open';
CREATE INDEX coin_requests_user_id ON coin_requests (user_id, created_at DESC);
CREATE INDEX coin_requests_newest ON coin_requests (created_at DESC);
