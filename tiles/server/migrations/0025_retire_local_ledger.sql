-- Baldosa's own coin ledger and vouchers are retired (ADR-0026, docs/05-coins-and-rentals.md §3): coins,
-- grants, the welcome bonus, vouchers and balances all live in the platform wallet, next to the store.
-- Rentals are paid with a hold in the wallet or with a pass.
--
-- Guard: a database whose ledger holds transfers must have been moved to the wallet first, with
-- `baldosa tiles admin migrate-ledger` from a release before this one (its successful run writes the audit
-- entry `wallet.migrate`), and no transfer may be newer than that run. Otherwise this migration stops
-- and nothing is dropped. A development database can simply be reset (`just db-reset`).

DO $$
DECLARE
    migrated timestamptz;
    newest   timestamptz;
BEGIN
    SELECT max(created_at) INTO newest FROM transfers;
    IF newest IS NULL THEN
        RETURN;
    END IF;
    SELECT max(created_at) INTO migrated FROM audit_log WHERE action = 'wallet.migrate';
    IF migrated IS NULL OR newest > migrated THEN
        RAISE EXCEPTION 'Baldosa''s ledger has transfers not moved to the platform wallet (newest %, last migration %): run `baldosa tiles admin migrate-ledger` from the previous release first (docs/runbooks/platform.md)',
            newest, migrated;
    END IF;
END;
$$;

-- Rentals: the coin payment is a wallet hold or nothing (a pass). Rentals paid from the old ledger keep
-- their price_paid; their transfer went to the wallet with the migration.
ALTER TABLE rentals DROP CONSTRAINT rentals_one_payment;
ALTER TABLE rentals DROP CONSTRAINT rentals_coins_paid;
ALTER TABLE rentals DROP COLUMN transfer_id;
ALTER TABLE rentals ADD CONSTRAINT rentals_coins_paid CHECK (hold_id IS NULL OR price_paid > 0);

-- A rental without a hold must have been paid with one of its renter's tile passes.
CREATE OR REPLACE FUNCTION rentals_paid() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.hold_id IS NULL AND NOT EXISTS (
        SELECT 1 FROM pass_uses
         WHERE rental_id = NEW.id AND kind = 'tile' AND user_id = NEW.renter_id
    ) THEN
        RAISE EXCEPTION 'rental % has neither a wallet hold nor a tile pass of its renter', NEW.id
            USING ERRCODE = 'check_violation', CONSTRAINT = 'rentals_paid';
    END IF;
    RETURN NULL;
END;
$$;

DROP TABLE voucher_redemptions;
DROP TABLE vouchers;
DROP TABLE postings;
DROP TABLE transfers;
DROP TABLE accounts;

DROP FUNCTION vouchers_count_redemption();
DROP FUNCTION ledger_check_transfer();
DROP FUNCTION ledger_apply_posting();
DROP FUNCTION ledger_guard_balance();
DROP FUNCTION ledger_new_account_empty();
DROP FUNCTION ledger_transfer_created_now();
DROP FUNCTION ledger_posting_same_transaction();
-- ledger_append_only() stays: audit_log's append-only triggers use it.
