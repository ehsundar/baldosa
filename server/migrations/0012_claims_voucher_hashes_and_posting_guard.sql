-- M3 review fixes (ADR-0013).
--
-- 1. Idempotency claims are tied to the request that made them. `claim_id` is fresh on every claim and
--    on every takeover of an abandoned claim; `store` and `release` match it, so a request whose claim
--    was taken over can neither overwrite nor delete the new claim.
-- 2. Vouchers remember the hash of the request that created them, so an admin retry with the same
--    Idempotency-Key but different terms is refused instead of answered with the first voucher.
-- 3. Postings can only be added to a transfer created in the same transaction: a finished transfer
--    cannot gain a balanced pair of postings later. Transfers must be stamped with the transaction's
--    own `now()`, so the check cannot be sidestepped with a chosen `created_at`.

ALTER TABLE action_idempotency
    ADD COLUMN claim_id uuid NOT NULL DEFAULT gen_random_uuid();

ALTER TABLE vouchers
    ADD COLUMN request_hash bytea CHECK (request_hash IS NULL OR octet_length(request_hash) = 32);

CREATE FUNCTION ledger_transfer_created_now() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.created_at IS DISTINCT FROM now() THEN
        RAISE EXCEPTION 'transfers are stamped with the current transaction''s time'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'transfers_created_now';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER transfers_created_now
    BEFORE INSERT ON transfers
    FOR EACH ROW EXECUTE FUNCTION ledger_transfer_created_now();

-- `now()` is the transaction's start time, so a transfer from an earlier transaction never matches.
CREATE FUNCTION ledger_posting_same_transaction() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    created timestamptz;
BEGIN
    SELECT created_at INTO created FROM transfers WHERE id = NEW.transfer_id;
    -- An unknown transfer is left to the foreign key.
    IF FOUND AND created <> now() THEN
        RAISE EXCEPTION 'postings are added only with their transfer, in the same transaction'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'postings_with_their_transfer';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER postings_with_their_transfer
    BEFORE INSERT ON postings
    FOR EACH ROW EXECUTE FUNCTION ledger_posting_same_transaction();
