-- Sessions instead of conversations (ADR-0074): from the moment somebody starts listening until it is stopped, with the
-- sound if they chose that.

ALTER TABLE conversations RENAME TO sessions;
ALTER INDEX conversations_pkey RENAME TO sessions_pkey;
ALTER INDEX conversations_day RENAME TO sessions_day;
-- The end of the last sound
ALTER TABLE sessions RENAME COLUMN ended_at TO heard_until;
ALTER TABLE sessions
    -- The device's own name for it. NULL for what was written down before there were sessions
    ADD COLUMN device_session uuid,
    -- The end of the last words that are written down
    ADD COLUMN said_until     timestamptz,
    -- The last piece that was taken, to notice one that comes twice or is missing
    ADD COLUMN last_seq       bigint      NOT NULL DEFAULT 0,
    -- On the server's clock
    ADD COLUMN last_piece_at  timestamptz NOT NULL DEFAULT now(),
    ADD COLUMN with_sound     boolean     NOT NULL DEFAULT false,
    -- Some of the sound could not be kept
    ADD COLUMN sound_missing  boolean     NOT NULL DEFAULT false,
    -- NULL while it goes on
    ADD COLUMN ended_at       timestamptz;
UPDATE sessions SET said_until = heard_until, ended_at = heard_until;

DROP INDEX conversations_user_id;
CREATE INDEX sessions_said_until ON sessions (user_id, said_until);
CREATE UNIQUE INDEX sessions_open ON sessions (user_id, device_session) WHERE ended_at IS NULL;

ALTER TABLE lines RENAME COLUMN conversation_id TO session_id;
ALTER INDEX lines_conversation_id RENAME TO lines_session_id;

-- The sound of a session, in parts of some minutes. A finished part is a WAV file in the private bucket.
CREATE TABLE recordings (
    id         bigint      GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    session_id bigint      NOT NULL REFERENCES sessions ON DELETE CASCADE,
    user_id    uuid        NOT NULL,
    started_at timestamptz NOT NULL,
    -- Of sound, without the header of the file
    bytes      bigint      NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    -- Nothing more is added
    finished   boolean     NOT NULL DEFAULT false,
    -- In the bucket since then, and no longer in recording_pieces
    stored_at  timestamptz
);
CREATE INDEX recordings_session_id ON recordings (session_id, id);
CREATE INDEX recordings_user_id ON recordings (user_id);
CREATE UNIQUE INDEX recordings_open ON recordings (session_id) WHERE NOT finished;

-- The sound of a part on its way to the bucket, as the device sent it.
CREATE TABLE recording_pieces (
    recording_id bigint NOT NULL REFERENCES recordings ON DELETE CASCADE,
    seq          bigint NOT NULL,
    sound        bytea  NOT NULL,
    PRIMARY KEY (recording_id, seq)
);
-- Sound does not get smaller
ALTER TABLE recording_pieces ALTER COLUMN sound SET STORAGE EXTERNAL;
