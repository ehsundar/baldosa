-- Signing in with a link by email (ADR-0069) and what people change about themselves (ADR-0070).
ALTER TABLE identities DROP CONSTRAINT identities_provider_check;
ALTER TABLE identities ADD CONSTRAINT identities_provider_check
    CHECK (provider IN ('google', 'dev', 'email'));

-- The address a link went to, the link and the code (hashes only), and how often a code was tried.
ALTER TABLE login_flows
    ADD COLUMN email           text,
    ADD COLUMN email_link_hash bytea UNIQUE CHECK (octet_length(email_link_hash) = 32),
    ADD COLUMN email_code_hash bytea CHECK (octet_length(email_code_hash) = 32),
    ADD COLUMN email_sent_at   timestamptz,
    ADD COLUMN email_tries     integer NOT NULL DEFAULT 0;

-- What the caps on sending count, for a day: the address (a hash) and the place that asked.
CREATE TABLE email_sends (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    email_hash bytea       NOT NULL CHECK (octet_length(email_hash) = 32),
    place      text        NOT NULL,
    sent_at    timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX email_sends_email_idx ON email_sends (email_hash, sent_at);
CREATE INDEX email_sends_place_idx ON email_sends (place, sent_at);

-- A name the person chose stays when a provider sends another one.
ALTER TABLE users ADD COLUMN name_chosen boolean NOT NULL DEFAULT false;
