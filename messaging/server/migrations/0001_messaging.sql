-- Messaging (docs/23-messaging.md §10, ADR-0030): copies, messages, dispatches, the inbox, preferences,
-- the dev connector's outbox, the admin log and BUI action results. The bus lives in schema `bus`
-- (`bus::migrate`). Recipients are identity user ids: no address is stored in clear.
-- Suppressions, provider events, endpoints and campaigns come with steps 4 and 6.

-- The wording of message templates: every revision of their CMS documents (`messaging.copy`), as
-- received. A refused revision never replaces the last valid one; a deleted or hidden document's
-- revisions are withdrawn.
CREATE TABLE copies (
    document_id  uuid        NOT NULL,
    rev          int         NOT NULL CHECK (rev > 0),
    template     text        NOT NULL,                       -- the message template (`external_ref` message:<id>)
    fields       jsonb       NOT NULL,
    status       text        NOT NULL CHECK (status IN ('valid', 'refused')),
    problems     jsonb       NOT NULL DEFAULT '[]',          -- sentences, for the admin
    received_at  timestamptz NOT NULL DEFAULT now(),
    withdrawn_at timestamptz,                                -- the document was deleted or hidden
    PRIMARY KEY (document_id, rev)
);
CREATE INDEX copies_in_use ON copies (template, received_at DESC) WHERE status = 'valid' AND withdrawn_at IS NULL;
CREATE INDEX copies_template ON copies (template, received_at DESC);

-- One request for one person.
CREATE TABLE messages (
    id              uuid        PRIMARY KEY,                 -- v7
    template        text        NOT NULL,
    user_id         uuid        NOT NULL,
    app             text        NOT NULL,                    -- who asked (`messaging` for its own, e.g. invitations)
    idempotency_key text        NOT NULL,
    params          jsonb       NOT NULL,
    category        text        NOT NULL CHECK (category IN ('transactional', 'service', 'invitation', 'marketing')),
    inviter         text,                                    -- invitations: who invited (one per inviter)
    copy_document   uuid,
    copy_rev        int,
    correlation_id  uuid,
    status          text        NOT NULL DEFAULT 'requested' CHECK (status IN ('requested', 'planned', 'skipped')),
    skip_reason     text,
    requested_at    timestamptz NOT NULL DEFAULT now(),
    send_at         timestamptz,
    planned_at      timestamptz,
    UNIQUE (app, idempotency_key, user_id),
    FOREIGN KEY (copy_document, copy_rev) REFERENCES copies (document_id, rev)
);
CREATE INDEX messages_user ON messages (user_id, requested_at DESC);
CREATE INDEX messages_template ON messages (template, requested_at DESC);
CREATE INDEX messages_recent ON messages (requested_at DESC);

-- One message on one external channel.
CREATE TABLE dispatches (
    id             uuid        PRIMARY KEY,                  -- v7; also the provider's idempotency key
    message_id     uuid        NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
    channel        text        NOT NULL,
    connector      text,
    status         text        NOT NULL CHECK (status IN ('queued', 'sent', 'failed', 'skipped', 'delivered', 'bounced', 'complained')),
    reason         text,
    address_masked text,                                     -- a•••@gmail.com
    address_hash   bytea,                                    -- SHA-256 of the normalised address
    provider_id    text,
    attempts       int         NOT NULL DEFAULT 0,
    queued_at      timestamptz NOT NULL DEFAULT now(),
    sent_at        timestamptz,
    final_at       timestamptz,
    UNIQUE (message_id, channel)
);
CREATE INDEX dispatches_recent ON dispatches (queued_at DESC);

-- What the person sees in their inbox, in every app.
CREATE TABLE inbox_items (
    id             uuid        PRIMARY KEY,                  -- v7
    message_id     uuid        NOT NULL UNIQUE REFERENCES messages (id) ON DELETE CASCADE,
    user_id        uuid        NOT NULL,
    app            text        NOT NULL,                     -- the app it belongs to (the template's prefix)
    title          text        NOT NULL,
    body           jsonb       NOT NULL,                     -- BUI components
    link           text,
    category       text        NOT NULL,
    before_sign_in boolean     NOT NULL DEFAULT false,       -- planned before the person first signed in
    created_at     timestamptz NOT NULL DEFAULT now(),
    read_at        timestamptz,
    archived_at    timestamptz
);
CREATE INDEX inbox_items_list ON inbox_items (user_id, archived_at, created_at DESC);
CREATE INDEX inbox_items_unread ON inbox_items (user_id) WHERE read_at IS NULL AND archived_at IS NULL;

-- Consent per person, category and channel; without a row, `[categories.*]` decides.
CREATE TABLE preferences (
    user_id    uuid        NOT NULL,
    category   text        NOT NULL CHECK (category IN ('service', 'invitation', 'marketing')),
    channel    text        NOT NULL,
    enabled    boolean     NOT NULL,
    source     text        NOT NULL CHECK (source IN ('settings', 'sign_up', 'import', 'unsubscribe', 'admin')),
    updated_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, category, channel)
);

-- What the `dev` connector would have sent (development and staging): shown in the admin's Outbox.
CREATE TABLE dev_outbox (
    dispatch_id    uuid        PRIMARY KEY REFERENCES dispatches (id) ON DELETE CASCADE,
    channel        text        NOT NULL,
    connector      text        NOT NULL,
    address_masked text        NOT NULL,
    content        jsonb       NOT NULL,                     -- the rendered content: subject, preheader, html, text, headers
    created_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX dev_outbox_recent ON dev_outbox (created_at DESC);

-- Who did what in the admin (resends, tests; later campaigns and suppressions).
CREATE TABLE admin_log (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    actor      uuid,
    action     text        NOT NULL,
    target     text        NOT NULL,
    details    jsonb       NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Replayable BUI action results (bui_server::idempotency).
CREATE TABLE action_idempotency (
    user_id      uuid        NOT NULL,
    action_id    text        NOT NULL,
    key          text        NOT NULL,
    request_hash bytea       NOT NULL,
    result       jsonb,
    claim_id     uuid        NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, action_id, key)
);
