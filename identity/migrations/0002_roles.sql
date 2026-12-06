-- Platform roles (ADR-0022): extra access on the one platform user. `admin` is everything everywhere;
-- `<app>.<role>` is one app's (`crm.editor`, `baldosa.admin`). Apps receive them in `X-Auth-Roles` and
-- map them to permissions themselves. Granted with `identity grant <email> <role>`.
CREATE TABLE user_roles (
    user_id    uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role       text        NOT NULL CHECK (role ~ '^[a-z][a-z0-9_]{0,31}(\.[a-z][a-z0-9_]{0,31})?$'),
    granted_at timestamptz NOT NULL DEFAULT now(),
    -- Who granted it: an operator's note (the CLI records `cli`), later an admin's user id.
    granted_by text        NOT NULL,
    PRIMARY KEY (user_id, role)
);
