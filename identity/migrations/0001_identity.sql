-- The platform identity database (docs/16-identity.md §5). One user per person across every app; apps
-- keep only this user's id and their own app data. IDs are UUIDv7 generated in Rust.

CREATE TABLE users (
    id              uuid        PRIMARY KEY,
    email           text        NOT NULL,
    email_verified  boolean     NOT NULL DEFAULT false,
    name            text,
    picture_url     text,
    status          text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    created_at      timestamptz NOT NULL DEFAULT now(),
    updated_at      timestamptz NOT NULL DEFAULT now(),
    last_sign_in_at timestamptz
);

-- One account per email: a second provider with a verified email joins the same user.
CREATE UNIQUE INDEX users_email_lower_key ON users (lower(email));

-- External accounts (a Google subject, or the dev sign-in's email) behind a user.
CREATE TABLE identities (
    provider     text        NOT NULL CHECK (provider IN ('google', 'dev')),
    subject      text        NOT NULL,
    user_id      uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    email        text        NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (provider, subject)
);

CREATE INDEX identities_user_id_idx ON identities (user_id);

-- Sessions. `browser`: the single sign-on cookie on the platform origin, sent to every app through the
-- gateway. `native`: a refresh-token grant for one app (iOS); the token rotates on every refresh and
-- the previous hash is kept so a replayed (stolen) refresh token revokes the whole session.
CREATE TABLE sessions (
    id                  uuid        PRIMARY KEY,
    user_id             uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind                text        NOT NULL CHECK (kind IN ('browser', 'native')),
    -- The app the user signed in from (browser) or the app the grant is for (native).
    app_id              text        NOT NULL,
    token_hash          bytea       NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    previous_token_hash bytea       UNIQUE CHECK (octet_length(previous_token_hash) = 32),
    user_agent          text,
    ip                  text,
    created_at          timestamptz NOT NULL DEFAULT now(),
    last_seen_at        timestamptz NOT NULL DEFAULT now(),
    expires_at          timestamptz NOT NULL,
    revoked_at          timestamptz,
    CHECK (expires_at > created_at)
);

CREATE INDEX sessions_user_id_created_at_idx ON sessions (user_id, created_at);
CREATE INDEX sessions_expires_at_idx ON sessions (expires_at);

-- A sign-in in progress: what the app asked for, and the provider round trip's secrets. The flow token
-- (only its hash is stored) is also the provider `state` and sits in a short cookie, so the callback
-- only completes in the browser that started it.
CREATE TABLE login_flows (
    flow_hash         bytea       PRIMARY KEY CHECK (octet_length(flow_hash) = 32),
    app_id            text        NOT NULL,
    -- Browser sign-in: the same-origin path to return to.
    return_to         text,
    -- Native authorisation (code + PKCE): where to send the code, the app's state and its challenge.
    redirect_uri      text,
    client_state      text,
    code_challenge    text,
    provider          text,
    provider_nonce    text,
    provider_verifier text,
    created_at        timestamptz NOT NULL DEFAULT now(),
    expires_at        timestamptz NOT NULL,
    CHECK ((return_to IS NULL) <> (redirect_uri IS NULL)),
    CHECK (redirect_uri IS NULL OR code_challenge IS NOT NULL)
);

CREATE INDEX login_flows_expires_at_idx ON login_flows (expires_at);

-- Single-use authorisation codes for native apps (exchanged at POST /auth/token with the PKCE verifier).
CREATE TABLE auth_codes (
    code_hash      bytea       PRIMARY KEY CHECK (octet_length(code_hash) = 32),
    user_id        uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    app_id         text        NOT NULL,
    redirect_uri   text        NOT NULL,
    code_challenge text        NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz NOT NULL
);

CREATE INDEX auth_codes_expires_at_idx ON auth_codes (expires_at);

-- Who signed in where, how and when (and failed attempts): the trail for support and regulation.
CREATE TABLE sign_in_events (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    at         timestamptz NOT NULL DEFAULT now(),
    user_id    uuid        REFERENCES users (id) ON DELETE SET NULL,
    app_id     text        NOT NULL,
    provider   text        NOT NULL,
    outcome    text        NOT NULL CHECK (outcome IN ('success', 'refused', 'suspended', 'error')),
    ip         text,
    user_agent text,
    detail     text
);

CREATE INDEX sign_in_events_user_id_at_idx ON sign_in_events (user_id, at);
