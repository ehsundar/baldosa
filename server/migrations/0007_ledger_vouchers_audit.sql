-- Coins: a closed-loop, double-entry ledger (docs/05-coins-and-rentals.md, ADR-0004), vouchers and the
-- admin audit log (docs/04-data-model.md).
--
-- The database holds the money invariants itself:
--   * every transfer has at least two non-zero postings that sum to zero (deferred constraint triggers);
--   * accounts.balance is maintained by a trigger on postings, so it always equals the sum of the
--     account's postings, and nothing else may change it;
--   * member balances never go negative (CHECK);
--   * every transfer has a unique idempotency key;
--   * ledger rows (transfers, postings, redemptions) and audit entries are immutable and never deleted.
-- Caps (grant size, voucher amount, balance ceiling…) are config-driven (docs/14-limits.md) and enforced
-- by the application; the database enforces structure.

-- One account per member (created on the member's first coin movement) plus the system accounts.
CREATE TABLE accounts (
    id         uuid        PRIMARY KEY,
    -- RESTRICT: ledger rows are never deleted, so a user who ever held coins cannot be hard-deleted.
    user_id    uuid        UNIQUE REFERENCES users (id) ON DELETE RESTRICT,
    kind       text        NOT NULL CHECK (kind IN ('member', 'mint', 'revenue')),
    balance    bigint      NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT accounts_member_has_user CHECK ((kind = 'member') = (user_id IS NOT NULL)),
    CONSTRAINT member_balance_non_negative CHECK (kind <> 'member' OR balance >= 0)
);

-- Exactly one of each system account.
CREATE UNIQUE INDEX accounts_one_per_system_kind ON accounts (kind) WHERE kind <> 'member';

-- Fixed ids for the system accounts (mirrored in baldosa-api's ledger module).
INSERT INTO accounts (id, kind) VALUES
    ('00000000-0000-7000-8000-000000000001', 'mint'),
    ('00000000-0000-7000-8000-000000000002', 'revenue');

CREATE TABLE transfers (
    id              uuid        PRIMARY KEY,
    kind            text        NOT NULL CHECK (kind IN ('welcome', 'grant', 'voucher', 'rent', 'refund')),
    -- Namespaced by the caller: `grant:{actor}:{client key}`, `voucher:{voucher}:{user}`, `welcome:{user}`.
    idempotency_key text        NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 512),
    -- SHA-256 of the canonical request, so a reused key with a different request is detected.
    request_hash    bytea       NOT NULL CHECK (octet_length(request_hash) = 32),
    -- The admin (or member) who caused it; null for the CLI and the system.
    created_by      uuid        REFERENCES users (id) ON DELETE RESTRICT,
    memo            text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT transfers_idempotency UNIQUE (idempotency_key)
);

CREATE TABLE postings (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    transfer_id uuid   NOT NULL REFERENCES transfers (id) ON DELETE RESTRICT,
    account_id  uuid   NOT NULL REFERENCES accounts (id) ON DELETE RESTRICT,
    amount      bigint NOT NULL CHECK (amount <> 0),
    UNIQUE (transfer_id, account_id)
);

-- Wallet history: an account's postings, newest first.
CREATE INDEX postings_account_id_id_idx ON postings (account_id, id);

-- Balanced transfers: checked at commit, once every posting of the transfer is in.
CREATE FUNCTION ledger_check_transfer() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    t     uuid;
    n     bigint;
    total numeric;
BEGIN
    IF TG_TABLE_NAME = 'transfers' THEN
        t := NEW.id;
    ELSE
        t := NEW.transfer_id;
    END IF;
    SELECT count(*), COALESCE(sum(amount), 0) INTO n, total FROM postings WHERE transfer_id = t;
    IF n < 2 THEN
        RAISE EXCEPTION 'transfer % has % postings; at least two are needed', t, n
            USING ERRCODE = 'check_violation', CONSTRAINT = 'transfers_balanced';
    END IF;
    IF total <> 0 THEN
        RAISE EXCEPTION 'postings of transfer % sum to %, not zero', t, total
            USING ERRCODE = 'check_violation', CONSTRAINT = 'transfers_balanced';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER transfers_balanced
    AFTER INSERT ON transfers
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION ledger_check_transfer();

CREATE CONSTRAINT TRIGGER postings_balanced
    AFTER INSERT ON postings
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION ledger_check_transfer();

-- Materialised balances: every posting moves its account's balance in the same statement.
CREATE FUNCTION ledger_apply_posting() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE accounts SET balance = balance + NEW.amount WHERE id = NEW.account_id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER postings_apply
    AFTER INSERT ON postings
    FOR EACH ROW EXECUTE FUNCTION ledger_apply_posting();

-- Only postings may change a balance (the apply trigger runs one level deeper than any statement).
CREATE FUNCTION ledger_guard_balance() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.balance IS DISTINCT FROM OLD.balance AND pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION 'account balances change only through postings'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'accounts_balance_from_postings';
    END IF;
    IF NEW.kind IS DISTINCT FROM OLD.kind OR NEW.user_id IS DISTINCT FROM OLD.user_id THEN
        RAISE EXCEPTION 'an account''s kind and owner never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'accounts_immutable_owner';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER accounts_balance_guard
    BEFORE UPDATE ON accounts
    FOR EACH ROW EXECUTE FUNCTION ledger_guard_balance();

-- Accounts are created with a zero balance.
CREATE FUNCTION ledger_new_account_empty() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.balance <> 0 THEN
        RAISE EXCEPTION 'accounts start with a zero balance'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'accounts_balance_from_postings';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER accounts_start_empty
    BEFORE INSERT ON accounts
    FOR EACH ROW EXECUTE FUNCTION ledger_new_account_empty();

-- Append-only tables: no UPDATE, DELETE or TRUNCATE.
CREATE FUNCTION ledger_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% rows are immutable', TG_TABLE_NAME
        USING ERRCODE = 'check_violation', CONSTRAINT = TG_TABLE_NAME || '_append_only';
END;
$$;

CREATE TRIGGER transfers_append_only
    BEFORE UPDATE OR DELETE ON transfers
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER transfers_no_truncate
    BEFORE TRUNCATE ON transfers
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER postings_append_only
    BEFORE UPDATE OR DELETE ON postings
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER postings_no_truncate
    BEFORE TRUNCATE ON postings
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER accounts_no_delete
    BEFORE DELETE ON accounts
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER accounts_no_truncate
    BEFORE TRUNCATE ON accounts
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();

-- Vouchers (docs/05-coins-and-rentals.md §4). Codes are stored normalised (upper case, `A-Z 0-9 -`).
CREATE TABLE vouchers (
    id              uuid        PRIMARY KEY,
    code            text        NOT NULL UNIQUE CHECK (code ~ '^[A-Z0-9]+(-[A-Z0-9]+)*$'),
    amount          bigint      NOT NULL CHECK (amount > 0),
    max_redemptions int         NOT NULL CHECK (max_redemptions > 0),
    -- Maintained by a trigger on voucher_redemptions, so the cap holds in the database.
    redeemed_count  int         NOT NULL DEFAULT 0
                                CHECK (redeemed_count >= 0 AND redeemed_count <= max_redemptions),
    expires_at      timestamptz,
    disabled_at     timestamptz,
    -- Admin's note ("family", "work"); never shown to members.
    note            text,
    created_by      uuid        REFERENCES users (id) ON DELETE RESTRICT,
    -- `{actor}:{client key}` of the request that created it, so a retried create returns the same voucher.
    idempotency_key text        UNIQUE,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);

CREATE TABLE voucher_redemptions (
    voucher_id  uuid        NOT NULL REFERENCES vouchers (id) ON DELETE RESTRICT,
    user_id     uuid        NOT NULL REFERENCES users (id) ON DELETE RESTRICT,
    transfer_id uuid        NOT NULL UNIQUE REFERENCES transfers (id) ON DELETE RESTRICT,
    -- The client's Idempotency-Key, so a retried redemption answers like the first one.
    request_key text        NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    -- One redemption per member per voucher.
    PRIMARY KEY (voucher_id, user_id)
);

CREATE INDEX voucher_redemptions_user_id_idx ON voucher_redemptions (user_id);

CREATE FUNCTION vouchers_count_redemption() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE vouchers SET redeemed_count = redeemed_count + 1 WHERE id = NEW.voucher_id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER voucher_redemptions_count
    AFTER INSERT ON voucher_redemptions
    FOR EACH ROW EXECUTE FUNCTION vouchers_count_redemption();

CREATE TRIGGER voucher_redemptions_append_only
    BEFORE UPDATE OR DELETE ON voucher_redemptions
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER voucher_redemptions_no_truncate
    BEFORE TRUNCATE ON voucher_redemptions
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER vouchers_no_delete
    BEFORE DELETE ON vouchers
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();

-- Every admin action (docs/05-coins-and-rentals.md §7). `actor_id` is null for the CLI.
CREATE TABLE audit_log (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id   uuid        REFERENCES users (id) ON DELETE RESTRICT,
    action     text        NOT NULL CHECK (action ~ '^[a-z_]+(\.[a-z_]+)*$'),
    details    jsonb       NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(details) = 'object'),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TRIGGER audit_log_append_only
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION ledger_append_only();
CREATE TRIGGER audit_log_no_truncate
    BEFORE TRUNCATE ON audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION ledger_append_only();
