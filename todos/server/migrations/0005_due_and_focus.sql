-- When a task is to be done, and how long someone has worked on it (todos/docs/todos.md §4).

-- A calendar day, without a time zone: "today" is a question for whoever asks.
ALTER TABLE tasks ADD COLUMN due_on date;
CREATE INDEX tasks_due_on ON tasks (user_id, due_on) WHERE due_on IS NOT NULL AND completed_at IS NULL;

-- One stretch of work on a task. The id comes from the client, which may send it twice.
CREATE TABLE task_focus (
    id         uuid        PRIMARY KEY,
    user_id    uuid        NOT NULL,
    task_id    bigint      NOT NULL REFERENCES tasks ON DELETE CASCADE,
    -- The day it was for the person, who may be anywhere
    day        date        NOT NULL,
    started_at timestamptz NOT NULL,
    seconds    integer     NOT NULL CHECK (seconds BETWEEN 1 AND 86400),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX task_focus_task_id ON task_focus (task_id, started_at DESC);
CREATE INDEX task_focus_day ON task_focus (user_id, day);
