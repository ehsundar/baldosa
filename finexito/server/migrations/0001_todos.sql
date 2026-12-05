-- Finexito's todo app (docs/17-finexito.md). Users are platform users: `users.id` is the identity
-- service's user id, created here on first sight. Colours are BUI tone names, never hex.

CREATE TABLE users (
    id         uuid PRIMARY KEY,
    email      text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE projects (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    parent_id    bigint REFERENCES projects ON DELETE CASCADE,
    name         text NOT NULL,
    colour       text NOT NULL DEFAULT 'neutral'
                 CHECK (colour IN ('neutral', 'info', 'positive', 'warning', 'danger')),
    is_inbox     boolean NOT NULL DEFAULT false,
    is_favourite boolean NOT NULL DEFAULT false,
    is_archived  boolean NOT NULL DEFAULT false,
    sort         text NOT NULL DEFAULT 'manual' CHECK (sort IN ('manual', 'priority', 'name', 'added')),
    position     integer NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX projects_user_id ON projects (user_id);
CREATE UNIQUE INDEX projects_one_inbox ON projects (user_id) WHERE is_inbox;

CREATE TABLE sections (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    project_id  bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    name        text NOT NULL,
    position    integer NOT NULL DEFAULT 0,
    is_archived boolean NOT NULL DEFAULT false,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sections_project_id ON sections (project_id);

CREATE TABLE tasks (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    project_id   bigint NOT NULL REFERENCES projects ON DELETE CASCADE,
    section_id   bigint REFERENCES sections ON DELETE CASCADE,
    parent_id    bigint REFERENCES tasks ON DELETE CASCADE,
    position     integer NOT NULL DEFAULT 0,
    content      text NOT NULL,
    description  text NOT NULL DEFAULT '',
    priority     smallint NOT NULL DEFAULT 4 CHECK (priority BETWEEN 1 AND 4),
    completed_at timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX tasks_project_id ON tasks (project_id);
CREATE INDEX tasks_user_id ON tasks (user_id);
CREATE INDEX tasks_parent_id ON tasks (parent_id);

CREATE TABLE labels (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    user_id      uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    name         text NOT NULL,
    colour       text NOT NULL DEFAULT 'neutral'
                 CHECK (colour IN ('neutral', 'info', 'positive', 'warning', 'danger')),
    is_favourite boolean NOT NULL DEFAULT false,
    position     integer NOT NULL DEFAULT 0,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX labels_name ON labels (user_id, lower(name));

CREATE TABLE task_labels (
    task_id  bigint NOT NULL REFERENCES tasks ON DELETE CASCADE,
    label_id bigint NOT NULL REFERENCES labels ON DELETE CASCADE,
    PRIMARY KEY (task_id, label_id)
);
CREATE INDEX task_labels_label_id ON task_labels (label_id);

CREATE TABLE favourite_filters (
    user_id    uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    slug       text NOT NULL,
    position   integer NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, slug)
);

-- BUI action results per (user, action, Idempotency-Key) (docs/12-server-driven-ui.md §4.3): a retry
-- with the same key and body replays the stored result.
CREATE TABLE action_idempotency (
    user_id      uuid NOT NULL REFERENCES users ON DELETE CASCADE,
    action_id    text NOT NULL,
    key          text NOT NULL CHECK (length(key) >= 1),
    request_hash bytea NOT NULL CHECK (octet_length(request_hash) = 32),
    claim_id     uuid NOT NULL,
    result       jsonb,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, action_id, key)
);
CREATE INDEX action_idempotency_created_at ON action_idempotency (created_at);
