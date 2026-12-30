-- Messages to an email address instead of a person, and what people write to us (ADR-0067).

-- Where a message goes when it is for whoever reads this address: `user_id` is then an id made from it, nobody's in
-- identity. Forgotten as soon as the message is sent, skipped or failed.
ALTER TABLE messages ADD COLUMN address text;

-- "Write to us". One row per message; the answer is given once.
CREATE TABLE contact_messages (
    id          uuid        PRIMARY KEY,                  -- v7
    app         text        NOT NULL,                     -- the app they wrote from
    user_id     uuid,                                     -- none: a visitor, who left an address
    email       text,                                     -- a visitor's; a person's is asked of identity
    body        text        NOT NULL,
    about       text,                                     -- the screen they came from
    device      text,                                     -- their browser, when they said so
    request_key text        UNIQUE,                       -- one press of Send is one message, however often it arrives
    created_at  timestamptz NOT NULL DEFAULT now(),
    answer      text,
    answered_by uuid,
    answered_at timestamptz,                              -- also when closed without an answer
    CHECK ((user_id IS NULL) <> (email IS NULL))
);
CREATE INDEX contact_messages_open ON contact_messages (created_at) WHERE answered_at IS NULL;
CREATE INDEX contact_messages_user ON contact_messages (user_id) WHERE user_id IS NOT NULL;
