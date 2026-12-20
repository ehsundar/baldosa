-- Finexito keeps no users table (ADR-0037): the caller comes from the gateway's headers on every
-- request, and `user_id` columns are plain platform user ids. The admin screens name people from a
-- small cache filled by identity's events (`finexito.people`) and by people's own writes.

ALTER TABLE projects DROP CONSTRAINT projects_user_id_fkey;
ALTER TABLE sections DROP CONSTRAINT sections_user_id_fkey;
ALTER TABLE tasks DROP CONSTRAINT tasks_user_id_fkey;
ALTER TABLE labels DROP CONSTRAINT labels_user_id_fkey;
ALTER TABLE favourite_filters DROP CONSTRAINT favourite_filters_user_id_fkey;
ALTER TABLE action_idempotency DROP CONSTRAINT action_idempotency_user_id_fkey;

CREATE TABLE people (
    id         uuid        PRIMARY KEY,
    email      text        NOT NULL,
    name       text,
    picture    text,
    status     text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    updated_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO people (id, email, updated_at) SELECT id, email, created_at FROM users;

DROP TABLE users;
