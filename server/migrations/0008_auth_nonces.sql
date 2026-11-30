-- Sign-in nonces (docs/07-auth.md §2): issued by POST /v1/auth/nonce, passed to Google Identity
-- Services, echoed in the ID token's `nonce` claim and consumed (deleted) by POST /v1/auth/google.
-- Single use and short-lived (`auth.sign_in_nonce_ttl_secs`). Only the SHA-256 is stored, like
-- session tokens. Numbered 0008 because 0007 is taken by the M3 ledger migration on its branch.

CREATE TABLE auth_nonces (
    nonce_hash bytea       PRIMARY KEY CHECK (octet_length(nonce_hash) = 32),
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    CHECK (expires_at > created_at)
);

-- Purging expired nonces when new ones are issued.
CREATE INDEX auth_nonces_expires_at_idx ON auth_nonces (expires_at);
