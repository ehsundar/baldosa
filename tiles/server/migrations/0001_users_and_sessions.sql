-- Users and server-issued sessions (docs/04-data-model.md, docs/07-auth.md).
-- IDs are UUIDv7 generated in Rust; timestamps are timestamptz (UTC).
-- Length caps (display name etc.) are config-driven (docs/14-limits.md) and enforced by the application.

CREATE TABLE users (
    id           uuid        PRIMARY KEY,
    -- Google subject. Nullable so local dev sign-in (BALDOSA_DEV_AUTH) and later providers
    -- (Sign in with Apple) can create users without one; unique when present.
    google_sub   text        UNIQUE,
    email        text        NOT NULL,
    display_name text        NOT NULL,
    avatar_url   text,
    role         text        NOT NULL DEFAULT 'member' CHECK (role IN ('member', 'admin')),
    status       text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    created_at   timestamptz NOT NULL DEFAULT now()
);

-- Admin look-ups by email (admin CLI: `baldosa tiles admin grant --email …`).
CREATE INDEX users_email_lower_idx ON users (lower(email));

CREATE TABLE sessions (
    id           uuid        PRIMARY KEY,
    user_id      uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- SHA-256 of the opaque 32-byte token; the token itself is never stored.
    token_hash   bytea       NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    client       text        NOT NULL CHECK (client IN ('web', 'ios')),
    created_at   timestamptz NOT NULL DEFAULT now(),
    expires_at   timestamptz NOT NULL,
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    CHECK (expires_at > created_at)
);

-- "Sign out everywhere", per-user session cap (evict oldest) and the sessions screen.
CREATE INDEX sessions_user_id_created_at_idx ON sessions (user_id, created_at);
