-- Documents made from templates, and their pictures (docs/22-content-templates.md §3, §7; ADR-0029).
-- Templates are files in the repository (cms/server/templates/), so `template` is their id, not a key.

-- The gateway's X-Auth-Name: shown as a document's owner ("by Ana").
ALTER TABLE users ADD COLUMN display_name text;

CREATE TABLE documents (
    id          uuid        PRIMARY KEY,
    template    text        NOT NULL,
    space       text        NOT NULL REFERENCES spaces (id),
    -- Who it belongs to. Apps create documents on behalf of a person (internal API).
    owner_id    uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- Field name → value, as the template says (validated by the CMS, never by SQL).
    data        jsonb       NOT NULL CHECK (jsonb_typeof(data) = 'object'),
    version     int         NOT NULL DEFAULT 1 CHECK (version >= 1),
    -- Moderation: a hidden document is shown to nobody but its owner and editors.
    hidden_at   timestamptz,
    hidden_reason text,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX documents_owner_idx ON documents (owner_id, template, updated_at DESC);
CREATE INDEX documents_template_idx ON documents (template, updated_at DESC);

-- Earlier versions, newest `limits.documents.revisions_kept` kept.
CREATE TABLE document_revisions (
    document_id uuid        NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    version     int         NOT NULL,
    data        jsonb       NOT NULL,
    saved_by    uuid        REFERENCES users (id) ON DELETE SET NULL,
    saved_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (document_id, version)
);

-- An upload slot: a presigned PUT to the private bucket at {prefix}incoming/{id}.
CREATE TABLE uploads (
    id             uuid        PRIMARY KEY,
    owner_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    content_type   text        NOT NULL,
    declared_bytes bigint      NOT NULL CHECK (declared_bytes > 0),
    actual_bytes   bigint      CHECK (actual_bytes > 0),
    -- pending: slot issued; completed: original received; expired: unusable, bytes deleted.
    status         text        NOT NULL DEFAULT 'pending'
                               CHECK (status IN ('pending', 'completed', 'expired')),
    expires_at     timestamptz NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    completed_at   timestamptz
);

CREATE INDEX uploads_owner_created_idx ON uploads (owner_id, created_at);
CREATE INDEX uploads_pending_idx ON uploads (expires_at) WHERE status <> 'completed';

-- A picture: a square crop of an upload's original. Processing runs on the bus (`media.process`):
-- variants in the public bucket at {prefix}i/{id}/{size}.webp, a lossless master privately at
-- {prefix}masters/{id}.webp that apps render their own sizes from.
CREATE TABLE images (
    id             uuid        PRIMARY KEY,
    owner_id       uuid        NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    upload_id      uuid        NOT NULL REFERENCES uploads (id) ON DELETE CASCADE,
    -- {x, y, size} in the oriented original; null = centred.
    crop           jsonb,
    -- Oriented size of the original, known once processed (re-cropping checks against it).
    original_width  int,
    original_height int,
    status         text        NOT NULL DEFAULT 'processing'
                               CHECK (status IN ('processing', 'ready', 'failed')),
    failure_reason text,
    accent_color   text        CHECK (accent_color ~ '^#[0-9A-F]{6}$'),
    -- SHA-256 of the master, so apps know when to render again.
    master_sha256  text,
    -- Moderation: variants deleted from the public bucket.
    withdrawn_at   timestamptz,
    created_at     timestamptz NOT NULL DEFAULT now(),
    settled_at     timestamptz,
    CONSTRAINT images_ready_has_master
        CHECK (status <> 'ready' OR (accent_color IS NOT NULL AND master_sha256 IS NOT NULL))
);

CREATE INDEX images_owner_idx ON images (owner_id, status);
CREATE INDEX images_upload_idx ON images (upload_id);

-- Which pictures a document's live version uses (cleanup keeps these).
CREATE TABLE document_images (
    document_id uuid NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    image_id    uuid NOT NULL REFERENCES images (id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, image_id)
);

CREATE INDEX document_images_image_idx ON document_images (image_id);

-- Moderation of documents is audited too (page_id stays null for them).
ALTER TABLE audit_log ADD COLUMN document_id uuid;
