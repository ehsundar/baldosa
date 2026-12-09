-- The content service (docs/18-cms.md, ADR-0021). Content lives in spaces; a page is addressed by
-- (space, path), has a draft (the row) and immutable published revisions. IDs are UUIDv7 from Rust.

-- Platform users who edited something: only the foreign key (the platform owns identity).
CREATE TABLE users (
    id         uuid        PRIMARY KEY,
    email      text        NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Where content is shown. `mounted`: shown inside the app at `base_path` under `/pages/…` through the
-- gateway mount; otherwise (the CMS's own `site`) at `base_path/…`.
CREATE TABLE spaces (
    id          text        PRIMARY KEY CHECK (id ~ '^[a-z][a-z0-9-]{0,31}$'),
    name        text        NOT NULL,
    description text        NOT NULL DEFAULT '',
    base_path   text        NOT NULL CHECK (base_path ~ '^/[a-z][a-z0-9-]*$'),
    mounted     boolean     NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now()
);

INSERT INTO spaces (id, name, description, base_path, mounted) VALUES
    ('site', 'ehsandar.dev', 'The CMS''s own pages and the blog, at /cms/.', '/cms', false),
    ('baldosa', 'Baldosa', 'Pages and snippets shown inside Baldosa, at /baldosa/pages/….', '/baldosa', true),
    ('finexito', 'Finexito', 'Pages and snippets shown inside Finexito, at /finexito/pages/….', '/finexito', true);

CREATE TABLE pages (
    id                    uuid        PRIMARY KEY,
    space_id              text        NOT NULL REFERENCES spaces (id),
    -- Lower-case words joined by `-`, segments by `/`: `listing/features`, `blog/hello-world`.
    path                  text        NOT NULL
        CHECK (path ~ '^[a-z0-9]+(-[a-z0-9]+)*(/[a-z0-9]+(-[a-z0-9]+)*)*$'),
    -- `page`: a screen; `post`: a dated page listed on the blog; `fragment`: a piece for embedding.
    kind                  text        NOT NULL CHECK (kind IN ('page', 'post', 'fragment')),
    title                 text        NOT NULL CHECK (title <> ''),
    summary               text        NOT NULL DEFAULT '',
    -- The draft's blocks: [{type: markdown|bui|fragment, …}], checked by the server on every write.
    blocks                jsonb       NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(blocks) = 'array'),
    -- Bumped on every draft change; writes name the version they saw (no lost updates).
    version               integer     NOT NULL DEFAULT 1 CHECK (version >= 1),
    -- What readers see; NULL = not published. `published_version` = the draft version it was made from.
    published_revision_id uuid,
    published_version     integer,
    first_published_at    timestamptz,
    created_by            uuid        REFERENCES users (id),
    updated_by            uuid        REFERENCES users (id),
    created_at            timestamptz NOT NULL DEFAULT now(),
    updated_at            timestamptz NOT NULL DEFAULT now(),
    UNIQUE (space_id, path)
);

CREATE TABLE page_revisions (
    id           uuid        PRIMARY KEY,
    page_id      uuid        NOT NULL REFERENCES pages (id) ON DELETE CASCADE,
    number       integer     NOT NULL CHECK (number >= 1),
    kind         text        NOT NULL CHECK (kind IN ('page', 'post', 'fragment')),
    title        text        NOT NULL,
    summary      text        NOT NULL,
    blocks       jsonb       NOT NULL CHECK (jsonb_typeof(blocks) = 'array'),
    published_by uuid        REFERENCES users (id),
    published_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (page_id, number)
);

ALTER TABLE pages ADD CONSTRAINT pages_published_revision_fk
    FOREIGN KEY (published_revision_id) REFERENCES page_revisions (id) ON DELETE SET NULL;

CREATE INDEX page_revisions_page_idx ON page_revisions (page_id, number DESC);
CREATE INDEX pages_posts_idx ON pages (space_id, first_published_at DESC)
    WHERE kind = 'post' AND published_revision_id IS NOT NULL;

-- Who changed what (shown on the admin home). `page_id` has no foreign key: deleted pages keep history.
CREATE TABLE audit_log (
    id      uuid        PRIMARY KEY,
    user_id uuid        REFERENCES users (id),
    action  text        NOT NULL,
    page_id uuid,
    summary text        NOT NULL,
    at      timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX audit_log_at_idx ON audit_log (at DESC);

-- Action results for replays: run at most once per (user, action, Idempotency-Key) (bui_server).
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
