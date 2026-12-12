-- The store and the wallet (docs/20-store.md, ADR-0025, ADR-0026). Users are platform users: `users.id`
-- is the identity service's user id, created here on first sight. The bus lives in schema `bus`
-- (bus::migrate, docs/21-bus.md); nothing here refers to it, and the store's own SQL never reads it
-- (CI prepares the query cache against these migrations only): it goes through `bus::inspect` / `bus::ops`.
--
-- Money is always an integer in the currency's minor units (`currency` is a lower-case ISO 4217 code,
-- or `coin`). Caps live in `[limits]` and are enforced by the application; the database enforces
-- structure and the ledger's invariants.

CREATE TABLE users (
    id         uuid PRIMARY KEY,
    email      text NOT NULL,
    name       text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- Shared: append-only tables refuse UPDATE, DELETE and TRUNCATE.
CREATE FUNCTION store_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION '% rows are immutable', TG_TABLE_NAME
        USING ERRCODE = 'check_violation', CONSTRAINT = TG_TABLE_NAME || '_append_only';
END;
$$;

-- --- Subscribers (apps that own grant types) --------------------------------------------------------

-- What each configured app last said about its grant types (GET {internal_url}/grant-types). A row
-- whose app left the configuration is kept (`configured = false`) so its products stay readable.
CREATE TABLE subscribers (
    id          text PRIMARY KEY CHECK (id ~ '^[a-z][a-z0-9_]*$'),
    internal_url text NOT NULL,
    configured  boolean NOT NULL DEFAULT true,
    healthy     boolean NOT NULL DEFAULT false,
    grant_types jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(grant_types) = 'array'),
    checked_at  timestamptz,
    last_ok_at  timestamptz,
    last_error  text
);

-- --- Catalogue ----------------------------------------------------------------------------------------

CREATE TABLE plans (
    id           uuid PRIMARY KEY,
    slug         text NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    name         text NOT NULL CHECK (length(name) >= 1),
    description  text NOT NULL DEFAULT '',
    -- A CMS fragment (`blocks/<name>`) shown instead of the description on BUI 1.2 clients.
    cms_fragment text CHECK (cms_fragment IS NULL OR cms_fragment ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    position     integer NOT NULL DEFAULT 0,
    visible      boolean NOT NULL DEFAULT true,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE products (
    id                  uuid PRIMARY KEY,
    sku                 text NOT NULL UNIQUE CHECK (sku ~ '^[a-z0-9]+(-[a-z0-9]+)*$'),
    plan_id             uuid NOT NULL REFERENCES plans ON DELETE RESTRICT,
    -- Null only inside the transaction that creates the product with its first revision.
    current_revision_id uuid,
    position            integer NOT NULL DEFAULT 0,
    archived_at         timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX products_plan_id ON products (plan_id);

-- Immutable: orders point at the revision they were bought from.
CREATE TABLE product_revisions (
    id          uuid PRIMARY KEY,
    product_id  uuid NOT NULL REFERENCES products ON DELETE RESTRICT,
    n           integer NOT NULL CHECK (n >= 1),
    -- The validated JSON as the admin wrote it (text, so its key order is kept) and its SHA-256.
    source      text NOT NULL,
    hash        bytea NOT NULL CHECK (octet_length(hash) = 32),
    name        text NOT NULL,
    description text NOT NULL DEFAULT '',
    -- [{"currency": "usd", "amount": 1000}, …] in the admin's order, `coin` resolved from "auto".
    prices      jsonb NOT NULL CHECK (jsonb_typeof(prices) = 'array'),
    -- [{"type", "quantity", "params"}, …]
    grants      jsonb NOT NULL CHECK (jsonb_typeof(grants) = 'array'),
    -- What each grant's app said about it (POST /grants/describe), same order: {"title", "lines", "icon"}.
    displays    jsonb NOT NULL CHECK (jsonb_typeof(displays) = 'array'),
    max_per_user integer CHECK (max_per_user IS NULL OR max_per_user >= 1),
    starts_at   timestamptz,
    ends_at     timestamptz,
    created_by  uuid REFERENCES users ON DELETE RESTRICT,
    created_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (product_id, n),
    CHECK (starts_at IS NULL OR ends_at IS NULL OR starts_at < ends_at)
);

ALTER TABLE products ADD CONSTRAINT products_current_revision
    FOREIGN KEY (current_revision_id) REFERENCES product_revisions DEFERRABLE INITIALLY DEFERRED;

CREATE TRIGGER product_revisions_append_only
    BEFORE UPDATE OR DELETE ON product_revisions
    FOR EACH ROW EXECUTE FUNCTION store_append_only();

-- --- Orders --------------------------------------------------------------------------------------------

-- One order per purchase (no basket). The state follows docs/20-store.md §4.3; it is derived from the
-- payment and the lines by the application.
CREATE TABLE orders (
    id            uuid PRIMARY KEY,
    user_id       uuid NOT NULL REFERENCES users ON DELETE RESTRICT,
    product_id    uuid NOT NULL REFERENCES products ON DELETE RESTRICT,
    revision_id   uuid NOT NULL REFERENCES product_revisions ON DELETE RESTRICT,
    currency      text NOT NULL CHECK (currency ~ '^[a-z]{3}$' OR currency = 'coin'),
    amount        bigint NOT NULL CHECK (amount > 0),
    -- `dev` or `stripe` for money; null for coins.
    provider      text CHECK (provider IN ('dev', 'stripe')),
    -- The provider's reference (a Checkout Session id).
    provider_ref  text,
    status        text NOT NULL CHECK (status IN ('pending', 'paid', 'fulfilled', 'attention', 'failed',
                                                  'expired', 'refunded', 'partly_refunded')),
    -- Why the order needs attention (a rejected or dead grant, a payment that did not match).
    attention     text,
    -- When the buyer consented to immediate supply (and the loss of the right of withdrawal).
    consented_at  timestamptz,
    -- An app path to go back to ("Back to Baldosa").
    return_path   text,
    -- The Idempotency-Key of the request that created it, so a retried purchase finds its order.
    request_key   text,
    paid_at       timestamptz,
    fulfilled_at  timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    CHECK ((currency = 'coin') = (provider IS NULL)),
    UNIQUE (user_id, request_key)
);
CREATE INDEX orders_user_id ON orders (user_id, created_at DESC);
CREATE INDEX orders_status ON orders (status) WHERE status IN ('pending', 'paid', 'attention');
CREATE INDEX orders_product_user ON orders (product_id, user_id);

-- One line per grant of the revision; its id is the `grant_id` apps key by.
CREATE TABLE order_lines (
    id         uuid PRIMARY KEY,
    order_id   uuid NOT NULL REFERENCES orders ON DELETE RESTRICT,
    n          smallint NOT NULL CHECK (n >= 0),
    grant_type text NOT NULL,
    quantity   bigint NOT NULL CHECK (quantity >= 1),
    params     jsonb NOT NULL DEFAULT '{}',
    display    jsonb NOT NULL DEFAULT '{}',
    status     text NOT NULL DEFAULT 'pending'
               CHECK (status IN ('pending', 'applied', 'rejected', 'dead', 'revoking', 'revoked',
                                 'not_revocable')),
    -- The app's words: `summary` when applied or revoked, `reason` when rejected or dead.
    summary    text,
    reason     text,
    -- Units already used when a revoke could not take everything back.
    used       bigint,
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (order_id, n)
);

-- Every grant event published to apps (`grant.issued`, `grant.revoke_requested`), keyed by its bus message
-- id: the pull endpoint (GET /internal/events) reads it, so it outlives the bus's retention, and dead
-- deliveries are traced back to their line through it. Never queried in schema `bus` by store SQL.
CREATE TABLE grant_events (
    message_id uuid PRIMARY KEY,
    grant_id   uuid NOT NULL REFERENCES order_lines ON DELETE RESTRICT,
    topic      text NOT NULL CHECK (topic IN ('grant.issued', 'grant.revoke_requested')),
    subscriber text NOT NULL,
    payload    jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grant_events_subscriber ON grant_events (subscriber, message_id);
CREATE INDEX grant_events_grant_id ON grant_events (grant_id);

CREATE TRIGGER grant_events_append_only
    BEFORE UPDATE OR DELETE ON grant_events
    FOR EACH ROW EXECUTE FUNCTION store_append_only();

-- Provider payments and refunds: what the buyer was charged and what reached the account.
CREATE TABLE payments (
    id               uuid PRIMARY KEY,
    order_id         uuid NOT NULL REFERENCES orders ON DELETE RESTRICT,
    provider         text NOT NULL CHECK (provider IN ('dev', 'stripe')),
    kind             text NOT NULL CHECK (kind IN ('charge', 'refund')),
    provider_ref     text,
    charged_currency text NOT NULL,
    charged_amount   bigint NOT NULL CHECK (charged_amount > 0),
    settled_currency text,
    settled_amount   bigint,
    settled_fee      bigint,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX payments_order_id ON payments (order_id);
CREATE UNIQUE INDEX payments_provider_ref ON payments (provider, kind, provider_ref)
    WHERE provider_ref IS NOT NULL;

-- --- Invoices --------------------------------------------------------------------------------------------

-- Gapless numbers per series and year: the row is locked while a number is taken, in the transaction
-- that writes the invoice.
CREATE TABLE invoice_counters (
    series text NOT NULL CHECK (series IN ('invoice', 'credit_note')),
    year   integer NOT NULL,
    last   bigint NOT NULL CHECK (last >= 0),
    PRIMARY KEY (series, year)
);

-- Immutable invoices and credit notes, in the currency charged.
CREATE TABLE invoices (
    id         uuid PRIMARY KEY,
    number     text NOT NULL UNIQUE,
    series     text NOT NULL CHECK (series IN ('invoice', 'credit_note')),
    year       integer NOT NULL,
    seq        bigint NOT NULL CHECK (seq >= 1),
    order_id   uuid NOT NULL REFERENCES orders ON DELETE RESTRICT,
    -- A credit note's invoice.
    invoice_id uuid REFERENCES invoices ON DELETE RESTRICT,
    seller     jsonb NOT NULL,
    buyer      jsonb NOT NULL,
    -- [{"title", "lines", "quantity"}]
    lines      jsonb NOT NULL CHECK (jsonb_typeof(lines) = 'array'),
    currency   text NOT NULL,
    total      bigint NOT NULL CHECK (total > 0),
    -- Tax lines (none until Stripe Tax is switched on).
    taxes      jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(taxes) = 'array'),
    -- Stripe's hosted invoice, when there is one.
    hosted_url text,
    issued_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (series, year, seq),
    CHECK ((series = 'credit_note') = (invoice_id IS NOT NULL))
);
CREATE UNIQUE INDEX invoices_one_per_order ON invoices (order_id) WHERE series = 'invoice';

CREATE TRIGGER invoices_append_only
    BEFORE UPDATE OR DELETE ON invoices
    FOR EACH ROW EXECUTE FUNCTION store_append_only();

-- --- The wallet (ADR-0026): Baldosa's ledger (its migrations 0007 and 0012), prefixed ---------------------
--
--   * every transfer has at least two non-zero postings that sum to zero (deferred constraint triggers);
--   * balances are maintained by a trigger on postings and change in no other way;
--   * member balances never go negative (CHECK);
--   * every transfer has a unique idempotency key and is stamped with its transaction's time; postings
--     are added only with their transfer;
--   * transfers, postings and redemptions are append-only.

-- One account per member (created on the first coin movement; no foreign key to `users`, because apps
-- move coins for people the store has not seen yet) plus the system accounts.
CREATE TABLE wallet_accounts (
    id         uuid PRIMARY KEY,
    user_id    uuid UNIQUE,
    kind       text NOT NULL CHECK (kind IN ('member', 'mint', 'revenue', 'holds')),
    balance    bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT wallet_accounts_member_has_user CHECK ((kind = 'member') = (user_id IS NOT NULL)),
    CONSTRAINT wallet_member_balance_non_negative CHECK (kind <> 'member' OR balance >= 0)
);
CREATE UNIQUE INDEX wallet_accounts_one_per_system_kind ON wallet_accounts (kind) WHERE kind <> 'member';

-- Fixed ids for the system accounts (mirrored in `wallet::ledger`).
INSERT INTO wallet_accounts (id, kind) VALUES
    ('00000000-0000-7000-8000-000000000001', 'mint'),
    ('00000000-0000-7000-8000-000000000002', 'revenue'),
    ('00000000-0000-7000-8000-000000000003', 'holds');

CREATE TABLE wallet_transfers (
    id              uuid PRIMARY KEY,
    kind            text NOT NULL CHECK (kind IN ('welcome', 'grant', 'voucher', 'purchase', 'spend', 'hold',
                                                  'capture', 'release', 'refund', 'reversal', 'migration')),
    -- Namespaced by the caller, e.g. `grant:{actor}:{key}`, `voucher:{voucher}:{user}`, `hold:{app}:{key}`.
    idempotency_key text NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 512),
    -- SHA-256 of the canonical request, so a reused key with a different request is detected.
    request_hash    bytea NOT NULL CHECK (octet_length(request_hash) = 32),
    -- Who caused it (an admin or member); null for apps, the CLI and the system.
    created_by      uuid,
    memo            text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT wallet_transfers_idempotency UNIQUE (idempotency_key)
);

CREATE TABLE wallet_postings (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    transfer_id uuid NOT NULL REFERENCES wallet_transfers ON DELETE RESTRICT,
    account_id  uuid NOT NULL REFERENCES wallet_accounts ON DELETE RESTRICT,
    amount      bigint NOT NULL CHECK (amount <> 0),
    UNIQUE (transfer_id, account_id)
);
CREATE INDEX wallet_postings_account_id_id ON wallet_postings (account_id, id);

CREATE FUNCTION wallet_check_transfer() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    t     uuid;
    n     bigint;
    total numeric;
BEGIN
    IF TG_TABLE_NAME = 'wallet_transfers' THEN
        t := NEW.id;
    ELSE
        t := NEW.transfer_id;
    END IF;
    SELECT count(*), COALESCE(sum(amount), 0) INTO n, total FROM wallet_postings WHERE transfer_id = t;
    IF n < 2 THEN
        RAISE EXCEPTION 'transfer % has % postings; at least two are needed', t, n
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_transfers_balanced';
    END IF;
    IF total <> 0 THEN
        RAISE EXCEPTION 'postings of transfer % sum to %, not zero', t, total
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_transfers_balanced';
    END IF;
    RETURN NULL;
END;
$$;

CREATE CONSTRAINT TRIGGER wallet_transfers_balanced
    AFTER INSERT ON wallet_transfers
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION wallet_check_transfer();

CREATE CONSTRAINT TRIGGER wallet_postings_balanced
    AFTER INSERT ON wallet_postings
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION wallet_check_transfer();

CREATE FUNCTION wallet_apply_posting() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    UPDATE wallet_accounts SET balance = balance + NEW.amount WHERE id = NEW.account_id;
    RETURN NULL;
END;
$$;

CREATE TRIGGER wallet_postings_apply
    AFTER INSERT ON wallet_postings
    FOR EACH ROW EXECUTE FUNCTION wallet_apply_posting();

CREATE FUNCTION wallet_guard_balance() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.balance IS DISTINCT FROM OLD.balance AND pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION 'account balances change only through postings'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_accounts_balance_from_postings';
    END IF;
    IF NEW.kind IS DISTINCT FROM OLD.kind OR NEW.user_id IS DISTINCT FROM OLD.user_id THEN
        RAISE EXCEPTION 'an account''s kind and owner never change'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_accounts_immutable_owner';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER wallet_accounts_balance_guard
    BEFORE UPDATE ON wallet_accounts
    FOR EACH ROW EXECUTE FUNCTION wallet_guard_balance();

CREATE FUNCTION wallet_new_account_empty() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.balance <> 0 THEN
        RAISE EXCEPTION 'accounts start with a zero balance'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_accounts_balance_from_postings';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER wallet_accounts_start_empty
    BEFORE INSERT ON wallet_accounts
    FOR EACH ROW EXECUTE FUNCTION wallet_new_account_empty();

CREATE FUNCTION wallet_transfer_created_now() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.created_at IS DISTINCT FROM now() THEN
        RAISE EXCEPTION 'transfers are stamped with the current transaction''s time'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_transfers_created_now';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER wallet_transfers_created_now
    BEFORE INSERT ON wallet_transfers
    FOR EACH ROW EXECUTE FUNCTION wallet_transfer_created_now();

CREATE FUNCTION wallet_posting_same_transaction() RETURNS trigger
LANGUAGE plpgsql AS $$
DECLARE
    created timestamptz;
BEGIN
    SELECT created_at INTO created FROM wallet_transfers WHERE id = NEW.transfer_id;
    IF FOUND AND created <> now() THEN
        RAISE EXCEPTION 'postings are added only with their transfer, in the same transaction'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'wallet_postings_with_their_transfer';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER wallet_postings_with_their_transfer
    BEFORE INSERT ON wallet_postings
    FOR EACH ROW EXECUTE FUNCTION wallet_posting_same_transaction();

CREATE TRIGGER wallet_transfers_append_only
    BEFORE UPDATE OR DELETE ON wallet_transfers
    FOR EACH ROW EXECUTE FUNCTION store_append_only();
CREATE TRIGGER wallet_transfers_no_truncate
    BEFORE TRUNCATE ON wallet_transfers
    FOR EACH STATEMENT EXECUTE FUNCTION store_append_only();
CREATE TRIGGER wallet_postings_append_only
    BEFORE UPDATE OR DELETE ON wallet_postings
    FOR EACH ROW EXECUTE FUNCTION store_append_only();
CREATE TRIGGER wallet_postings_no_truncate
    BEFORE TRUNCATE ON wallet_postings
    FOR EACH STATEMENT EXECUTE FUNCTION store_append_only();
CREATE TRIGGER wallet_accounts_no_delete
    BEFORE DELETE ON wallet_accounts
    FOR EACH ROW EXECUTE FUNCTION store_append_only();
CREATE TRIGGER wallet_accounts_no_truncate
    BEFORE TRUNCATE ON wallet_accounts
    FOR EACH STATEMENT EXECUTE FUNCTION store_append_only();

-- Coins an app reserved (member → holds) until it captures (holds → revenue) or releases (holds → member)
-- them; the store releases holds not settled by `expires_at` (a delayed `wallet.hold.expire` message).
CREATE TABLE wallet_holds (
    id                 uuid PRIMARY KEY,
    user_id            uuid NOT NULL,
    subscriber         text NOT NULL,
    amount             bigint NOT NULL CHECK (amount > 0),
    -- The app's key: a retried request answers with the same hold.
    idempotency_key    text NOT NULL CHECK (length(idempotency_key) BETWEEN 1 AND 256),
    memo               text,
    status             text NOT NULL DEFAULT 'held' CHECK (status IN ('held', 'captured', 'released')),
    -- Why it was released: `app` or `expired`.
    released_by        text CHECK (released_by IN ('app', 'expired')),
    hold_transfer_id   uuid NOT NULL REFERENCES wallet_transfers ON DELETE RESTRICT,
    settle_transfer_id uuid REFERENCES wallet_transfers ON DELETE RESTRICT,
    expires_at         timestamptz NOT NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    settled_at         timestamptz,
    UNIQUE (subscriber, idempotency_key),
    CHECK ((status = 'held') = (settle_transfer_id IS NULL)),
    CHECK ((status = 'released') = (released_by IS NOT NULL))
);
CREATE INDEX wallet_holds_user_id ON wallet_holds (user_id, created_at DESC);
CREATE INDEX wallet_holds_held ON wallet_holds (expires_at) WHERE status = 'held';

-- Vouchers (moved from Baldosa). Codes are stored normalised (upper case, `A-Z 0-9 -`).
CREATE TABLE vouchers (
    id              uuid PRIMARY KEY,
    code            text NOT NULL UNIQUE CHECK (code ~ '^[A-Z0-9]+(-[A-Z0-9]+)*$'),
    amount          bigint NOT NULL CHECK (amount > 0),
    max_redemptions integer NOT NULL CHECK (max_redemptions > 0),
    redeemed_count  integer NOT NULL DEFAULT 0
                    CHECK (redeemed_count >= 0 AND redeemed_count <= max_redemptions),
    expires_at      timestamptz,
    disabled_at     timestamptz,
    -- Admin's note; never shown to members.
    note            text,
    created_by      uuid REFERENCES users ON DELETE RESTRICT,
    -- `{actor}:{client key}` of the request that created it and its hash, so a retried create returns
    -- the same voucher and a different request under the same key is refused.
    idempotency_key text UNIQUE,
    request_hash    bytea CHECK (request_hash IS NULL OR octet_length(request_hash) = 32),
    created_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (expires_at IS NULL OR expires_at > created_at)
);

CREATE TABLE voucher_redemptions (
    voucher_id  uuid NOT NULL REFERENCES vouchers ON DELETE RESTRICT,
    user_id     uuid NOT NULL,
    transfer_id uuid NOT NULL UNIQUE REFERENCES wallet_transfers ON DELETE RESTRICT,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (voucher_id, user_id)
);
CREATE INDEX voucher_redemptions_user_id ON voucher_redemptions (user_id);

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
    FOR EACH ROW EXECUTE FUNCTION store_append_only();
CREATE TRIGGER vouchers_no_delete
    BEFORE DELETE ON vouchers
    FOR EACH ROW EXECUTE FUNCTION store_append_only();

-- --- As in every app ------------------------------------------------------------------------------------

-- BUI action results per (user, action, Idempotency-Key) (docs/12-server-driven-ui.md §4.3).
CREATE TABLE action_idempotency (
    user_id      uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    action_id    text NOT NULL,
    key          text NOT NULL CHECK (length(key) >= 1),
    request_hash bytea NOT NULL CHECK (octet_length(request_hash) = 32),
    claim_id     uuid NOT NULL,
    result       jsonb,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, action_id, key)
);
CREATE INDEX action_idempotency_created_at ON action_idempotency (created_at);

-- Every admin action and every coin movement an app asked for. `actor_id` is null for the CLI and apps.
CREATE TABLE audit_log (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor_id   uuid REFERENCES users ON DELETE RESTRICT,
    action     text NOT NULL CHECK (action ~ '^[a-z_]+(\.[a-z_]+)*$'),
    details    jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(details) = 'object'),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TRIGGER audit_log_append_only
    BEFORE UPDATE OR DELETE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION store_append_only();
CREATE TRIGGER audit_log_no_truncate
    BEFORE TRUNCATE ON audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION store_append_only();
