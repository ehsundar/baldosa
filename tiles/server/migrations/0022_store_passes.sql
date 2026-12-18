-- Passes from the platform store (docs/20-store.md §14, docs/05-coins-and-rentals.md §8,
-- docs/20-store-contract.md). Baldosa is the store's first subscriber: the store sells
-- `baldosa.tile_pass {days}` and `baldosa.renewal_pass {days}` and delivers each paid order line as a
-- signed `grant.issued` event; Baldosa keeps the passes here, a small ledger of its own.
--
-- The database holds the pass invariants itself:
--   * a grant is applied at most once (its store id is the primary key);
--   * a lot never hands out more passes than it holds (used + revoked <= quantity);
--   * a pass is used by its holder, for its kind and length only (composite foreign key);
--   * `used` is the number of pass_uses rows (a trigger keeps it, nobody writes it by hand);
--   * a rental without a coin payment was paid with a tile pass (deferred constraint trigger).

-- One applied grant: a lot of `quantity` passes of one kind and length for one user. Users are
-- keyed by their platform id (users.id, ADR-0016); a grant for a user Baldosa has not seen yet creates
-- the user first, the way their first sign-in would.
CREATE TABLE pass_grants (
    -- The store's grant id: delivering the same grant again finds this row and changes nothing.
    grant_id      uuid        PRIMARY KEY,
    order_id      uuid        NOT NULL,
    user_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind          text        NOT NULL CHECK (kind IN ('tile', 'renewal')),
    -- Length of each pass; the cap is limits.store.pass_days_max (application).
    days          int         NOT NULL CHECK (days >= 1),
    quantity      int         NOT NULL CHECK (quantity >= 1),
    -- Passes used (maintained by pass_uses_count) and taken back by a revoke.
    used          int         NOT NULL DEFAULT 0 CHECK (used >= 0),
    revoked       int         NOT NULL DEFAULT 0 CHECK (revoked >= 0),
    -- The bus message that delivered it (for support: "which delivery applied this").
    message_id    uuid        NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    revoked_at    timestamptz,
    revoke_reason text,
    CONSTRAINT pass_grants_within_quantity CHECK (used + revoked <= quantity),
    CONSTRAINT pass_grants_revoked_has_time CHECK ((revoked = 0) OR (revoked_at IS NOT NULL)),
    -- Target of pass_uses' composite key, so a use always matches its lot's holder, kind and length.
    CONSTRAINT pass_grants_use_key UNIQUE (grant_id, user_id, kind, days)
);

-- "Your passes" and picking the oldest lot with passes left.
CREATE INDEX pass_grants_available_idx ON pass_grants (user_id, kind, days, created_at)
    WHERE used + revoked < quantity;
CREATE INDEX pass_grants_user_idx ON pass_grants (user_id, created_at);

-- Grants Baldosa refused (answered `rejected`). A later revoke of such a grant is answered
-- `not_revocable` with nothing used; a revoke of a grant that is in neither table is retried (409),
-- since its issue may not have arrived yet (docs/20-store-contract.md).
CREATE TABLE pass_grant_rejections (
    grant_id   uuid        PRIMARY KEY,
    order_id   uuid        NOT NULL,
    -- Not a foreign key: the user may be unknown to Baldosa (that can be the reason).
    user_id    uuid        NOT NULL,
    grant_type text        NOT NULL,
    reason     text        NOT NULL,
    message_id uuid        NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Rentals may now be paid with a pass instead of coins: such a rental has no `rent` transfer and has
-- paid no coins (price_paid counts coins only; renewals with a pass add nothing to it).
ALTER TABLE rentals ALTER COLUMN transfer_id DROP NOT NULL;
ALTER TABLE rentals DROP CONSTRAINT rentals_price_paid_check;
ALTER TABLE rentals ADD CONSTRAINT rentals_price_paid_check CHECK (price_paid >= 0);
ALTER TABLE rentals ADD CONSTRAINT rentals_coins_paid
    CHECK (transfer_id IS NULL OR price_paid > 0);

-- One pass used for one rental (tile pass) or one extension (renewal pass), in the transaction that
-- rents or renews. The idempotency key is the action's (`rent:{user}:{key}` / `renew:{user}:{key}`,
-- the same namespace as the coin payment), so a retried action uses no second pass.
CREATE TABLE pass_uses (
    id              uuid        PRIMARY KEY,
    grant_id        uuid        NOT NULL,
    user_id         uuid        NOT NULL,
    kind            text        NOT NULL CHECK (kind IN ('tile', 'renewal')),
    days            int         NOT NULL,
    rental_id       uuid        NOT NULL REFERENCES rentals (id) ON DELETE CASCADE,
    idempotency_key text        NOT NULL UNIQUE,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT pass_uses_of_lot FOREIGN KEY (grant_id, user_id, kind, days)
        REFERENCES pass_grants (grant_id, user_id, kind, days) ON DELETE CASCADE
);

CREATE INDEX pass_uses_grant_idx ON pass_uses (grant_id);
CREATE INDEX pass_uses_rental_idx ON pass_uses (rental_id);

-- Every use counts against its lot; the CHECK on pass_grants refuses a use beyond its quantity.
CREATE FUNCTION pass_uses_count() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE pass_grants SET used = used + 1 WHERE grant_id = NEW.grant_id;
    RETURN NEW;
END;
$$;

CREATE TRIGGER pass_uses_count
    AFTER INSERT ON pass_uses
    FOR EACH ROW EXECUTE FUNCTION pass_uses_count();

-- A rental without a coin payment must have been paid with a tile pass by the end of its
-- transaction (the pass use is written after the rental row it points to).
CREATE FUNCTION rentals_paid() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.transfer_id IS NULL AND NOT EXISTS (
        SELECT 1 FROM pass_uses WHERE rental_id = NEW.id AND kind = 'tile'
    ) THEN
        RAISE EXCEPTION 'rental % has neither a coin payment nor a tile pass', NEW.id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'rentals_paid';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER rentals_paid
    AFTER INSERT ON rentals
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION rentals_paid();
