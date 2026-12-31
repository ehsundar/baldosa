-- What was said around a device (scribe/docs/scribe.md). Only text: the sound is never stored anywhere.

-- Lines without a long silence between them.
CREATE TABLE conversations (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id    uuid        NOT NULL,
    -- The calendar day where the device was when it began
    day        date        NOT NULL,
    started_at timestamptz NOT NULL,
    ended_at   timestamptz NOT NULL CHECK (ended_at >= started_at)
);
CREATE INDEX conversations_user_id ON conversations (user_id, ended_at DESC);
CREATE INDEX conversations_day ON conversations (user_id, day DESC, started_at);

CREATE TABLE lines (
    id              bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    conversation_id bigint      NOT NULL REFERENCES conversations ON DELETE CASCADE,
    user_id         uuid        NOT NULL,
    started_at      timestamptz NOT NULL,
    ended_at        timestamptz NOT NULL CHECK (ended_at >= started_at),
    -- `en` or `fa`
    lang            text        NOT NULL,
    text            text        NOT NULL CHECK (text <> '')
);
CREATE INDEX lines_conversation_id ON lines (conversation_id, id);
CREATE INDEX lines_user_id ON lines (user_id, id DESC);
