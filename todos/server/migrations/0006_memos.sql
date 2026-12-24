-- Voice memos on tasks, recorded on a paired device (todos/docs/todos.md §8). Small (11 KB a second, a minute at most)
-- and private, so they are here with their task and go with it.
CREATE TABLE task_memos (
    id          uuid        PRIMARY KEY,
    user_id     uuid        NOT NULL,
    task_id     bigint      NOT NULL REFERENCES tasks ON DELETE CASCADE,
    day         date        NOT NULL,
    recorded_at timestamptz NOT NULL,
    seconds     integer     NOT NULL CHECK (seconds BETWEEN 1 AND 600),
    -- A WAV file
    audio       bytea       NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX task_memos_task_id ON task_memos (task_id, recorded_at DESC);
CREATE INDEX task_memos_user_id ON task_memos (user_id);
