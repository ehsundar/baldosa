-- Guards found in review of the store passes (0022) and wallet holds (0023); 0022/0023 are applied, so
-- the fixes live here (docs/04-data-model.md).

-- A deleted pass use (its rental deleted: seed reset, a user's hard delete) gives the pass back, so
-- `pass_grants.used` always equals the number of uses.
CREATE FUNCTION pass_uses_uncount() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE pass_grants SET used = used - 1 WHERE grant_id = OLD.grant_id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER pass_uses_uncount
    AFTER DELETE ON pass_uses
    FOR EACH ROW EXECUTE FUNCTION pass_uses_uncount();

-- A rental paid with a tile pass must be paid with one of its renter's passes.
CREATE OR REPLACE FUNCTION rentals_paid() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.transfer_id IS NULL AND NEW.hold_id IS NULL AND NOT EXISTS (
        SELECT 1 FROM pass_uses
         WHERE rental_id = NEW.id AND kind = 'tile' AND user_id = NEW.renter_id
    ) THEN
        RAISE EXCEPTION 'rental % has neither a coin payment nor a tile pass of its renter', NEW.id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'rentals_paid';
    END IF;
    RETURN NULL;
END;
$$;

-- A store grant is either applied (pass_grants) or rejected (pass_grant_rejections), never both: a
-- grant answered `rejected` must never be applied by a later delivery, and an applied one never
-- rejected. Concurrent deliveries of one grant serialise on an advisory lock on its id.
CREATE FUNCTION pass_grant_applied_or_rejected() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtextextended('pass_grant:' || NEW.grant_id::text, 0));
    IF TG_TABLE_NAME = 'pass_grants' THEN
        IF EXISTS (SELECT 1 FROM pass_grant_rejections WHERE grant_id = NEW.grant_id) THEN
            RAISE EXCEPTION 'grant % was rejected', NEW.grant_id
                USING ERRCODE = 'check_violation', CONSTRAINT = 'pass_grant_applied_or_rejected';
        END IF;
    ELSIF EXISTS (SELECT 1 FROM pass_grants WHERE grant_id = NEW.grant_id) THEN
        RAISE EXCEPTION 'grant % was applied', NEW.grant_id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'pass_grant_applied_or_rejected';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER pass_grants_not_rejected
    BEFORE INSERT ON pass_grants
    FOR EACH ROW EXECUTE FUNCTION pass_grant_applied_or_rejected();

CREATE TRIGGER pass_grant_rejections_not_applied
    BEFORE INSERT ON pass_grant_rejections
    FOR EACH ROW EXECUTE FUNCTION pass_grant_applied_or_rejected();
