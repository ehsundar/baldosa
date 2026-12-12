-- The one-off ledger migration from apps (docs/20-store-contract.md "Ledger migration", ADR-0026 §4).
--
-- 1. Imported transfers keep the app's original kind, time and id in `metadata`.
-- 2. Vouchers are found by `code_hash` (SHA-256 of the normalised code), so vouchers moved from an app
--    keep working without their plaintext code; imported vouchers have no `code`. `source`/`source_id`
--    make an import idempotent.
-- 3. Imported redemptions have no store transfer (their coins arrive as `migration` transfers) and keep
--    their original time.

ALTER TABLE wallet_transfers ADD COLUMN metadata jsonb CHECK (metadata IS NULL OR jsonb_typeof(metadata) = 'object');

ALTER TABLE vouchers ADD COLUMN code_hash bytea;
UPDATE vouchers SET code_hash = sha256(convert_to(code, 'UTF8'));
ALTER TABLE vouchers
    ALTER COLUMN code_hash SET NOT NULL,
    ADD CONSTRAINT vouchers_code_hash_key UNIQUE (code_hash),
    ADD CONSTRAINT vouchers_code_hash_length CHECK (octet_length(code_hash) = 32),
    ALTER COLUMN code DROP NOT NULL,
    ADD COLUMN source    text,
    ADD COLUMN source_id text,
    ADD CONSTRAINT vouchers_source UNIQUE (source, source_id),
    ADD CONSTRAINT vouchers_source_pair CHECK ((source IS NULL) = (source_id IS NULL)),
    -- Imported vouchers carry their original expiry, which may be in the past.
    DROP CONSTRAINT vouchers_check1,
    ADD CONSTRAINT vouchers_expiry_after_creation
        CHECK (source IS NOT NULL OR expires_at IS NULL OR expires_at > created_at),
    -- A store voucher always has its code; an imported one never does.
    ADD CONSTRAINT vouchers_code_unless_imported CHECK ((code IS NULL) = (source IS NOT NULL));

ALTER TABLE voucher_redemptions
    ALTER COLUMN transfer_id DROP NOT NULL,
    ADD COLUMN imported boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT voucher_redemptions_transfer_unless_imported CHECK ((transfer_id IS NULL) = imported);
