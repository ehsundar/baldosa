-- Rentals paid from the platform wallet (ADR-0026, docs/05-coins-and-rentals.md §3, docs/20-store.md §7).
--
-- With `store.wallet = "store"` a coin payment is a hold in the store's wallet: Baldosa places the hold,
-- then writes the rental (or the extension), a `wallet_holds` row and a `wallet.capture` bus message in
-- one transaction; the bus captures after commit. A hold the store released before the capture becomes
-- an attention row for the admin, never a silently free tile.
--
-- Baldosa's own ledger tables stay (local mode, history, the migration); retiring them is a later
-- migration (docs/runbooks/platform.md).

CREATE TABLE wallet_holds (
    -- The store's hold id.
    hold_id         uuid        PRIMARY KEY,
    -- The action's key, in the namespace of the coin payment: rent:{user}:{key} / renew:{user}:{key}.
    idempotency_key text        NOT NULL UNIQUE,
    user_id         uuid        NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    rental_id       uuid        NOT NULL REFERENCES rentals (id) ON DELETE RESTRICT,
    purpose         text        NOT NULL CHECK (purpose IN ('rent', 'renew')),
    amount          bigint      NOT NULL CHECK (amount > 0),
    days            int         NOT NULL CHECK (days >= 1),
    -- held → captured, or held → lost (the store released it first; see wallet_attention).
    status          text        NOT NULL DEFAULT 'held' CHECK (status IN ('held', 'captured', 'lost')),
    created_at      timestamptz NOT NULL DEFAULT now(),
    settled_at      timestamptz,
    CONSTRAINT wallet_holds_settled_has_time CHECK ((status = 'held') = (settled_at IS NULL))
);

CREATE INDEX wallet_holds_rental_idx ON wallet_holds (rental_id);
CREATE INDEX wallet_holds_held_idx ON wallet_holds (created_at) WHERE status = 'held';

-- The first payment of a rental is a coin transfer (local), a hold (store) or a tile pass; never two.
-- The rental row is written before its wallet_holds row, so the reference is checked at commit.
ALTER TABLE rentals ADD COLUMN hold_id uuid UNIQUE;
ALTER TABLE rentals ADD CONSTRAINT rentals_hold_fkey FOREIGN KEY (hold_id)
    REFERENCES wallet_holds (hold_id) DEFERRABLE INITIALLY DEFERRED;
ALTER TABLE rentals ADD CONSTRAINT rentals_one_payment CHECK (transfer_id IS NULL OR hold_id IS NULL);
ALTER TABLE rentals DROP CONSTRAINT rentals_coins_paid;
ALTER TABLE rentals ADD CONSTRAINT rentals_coins_paid
    CHECK ((transfer_id IS NULL AND hold_id IS NULL) OR price_paid > 0);

-- A rental with neither a coin transfer nor a hold must have been paid with a tile pass.
CREATE OR REPLACE FUNCTION rentals_paid() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.transfer_id IS NULL AND NEW.hold_id IS NULL AND NOT EXISTS (
        SELECT 1 FROM pass_uses WHERE rental_id = NEW.id AND kind = 'tile'
    ) THEN
        RAISE EXCEPTION 'rental % has neither a coin payment nor a tile pass', NEW.id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'rentals_paid';
    END IF;
    RETURN NULL;
END;
$$;

-- Holds whose capture failed for good: the store released them (expiry) before Baldosa captured, or
-- the store does not know them, or every capture attempt failed. The rental stays (the member did
-- nothing wrong); an admin decides (charge again, grant, cancel) and resolves the row.
CREATE TABLE wallet_attention (
    id          bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    hold_id     uuid        NOT NULL UNIQUE REFERENCES wallet_holds (hold_id) ON DELETE RESTRICT,
    reason      text        NOT NULL CHECK (reason IN ('hold_released', 'hold_unknown', 'capture_failed')),
    detail      text        NOT NULL DEFAULT '',
    created_at  timestamptz NOT NULL DEFAULT now(),
    resolved_at timestamptz,
    resolved_by uuid        REFERENCES users (id) ON DELETE RESTRICT,
    CONSTRAINT wallet_attention_resolved_by_needs_time CHECK (resolved_by IS NULL OR resolved_at IS NOT NULL)
);

CREATE INDEX wallet_attention_open_idx ON wallet_attention (created_at) WHERE resolved_at IS NULL;
