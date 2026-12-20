-- The store keeps no users table (ADR-0037): the caller comes from the gateway's headers on every
-- request, and the columns that name a person are plain platform user ids. Buyers' and admins' names
-- and emails come from a small cache filled by identity's events (`store.people`) and by people's own
-- writes (a checkout writes the buyer's row from their headers).

ALTER TABLE product_revisions DROP CONSTRAINT product_revisions_created_by_fkey;
ALTER TABLE orders DROP CONSTRAINT orders_user_id_fkey;
ALTER TABLE vouchers DROP CONSTRAINT vouchers_created_by_fkey;
ALTER TABLE action_idempotency DROP CONSTRAINT action_idempotency_user_id_fkey;
ALTER TABLE audit_log DROP CONSTRAINT audit_log_actor_id_fkey;

CREATE TABLE people (
    id         uuid        PRIMARY KEY,
    email      text        NOT NULL,
    name       text,
    picture    text,
    status     text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    updated_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO people (id, email, name, updated_at) SELECT id, email, name, updated_at FROM users;

DROP TABLE users;
