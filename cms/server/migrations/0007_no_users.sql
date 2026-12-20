-- The CMS keeps no users table (ADR-0037): the caller comes from the gateway's headers on every
-- request, and the columns that name a person are plain platform user ids. Names of other people
-- (owners, editors, publishers, who shared a page) come from a small cache filled by identity's events
-- (`cms.people`) and by people's own writes.

ALTER TABLE pages DROP CONSTRAINT pages_created_by_fkey;
ALTER TABLE pages DROP CONSTRAINT pages_updated_by_fkey;
ALTER TABLE page_revisions DROP CONSTRAINT page_revisions_published_by_fkey;
ALTER TABLE audit_log DROP CONSTRAINT audit_log_user_id_fkey;
ALTER TABLE action_idempotency DROP CONSTRAINT action_idempotency_user_id_fkey;
ALTER TABLE documents DROP CONSTRAINT documents_owner_id_fkey;
ALTER TABLE document_revisions DROP CONSTRAINT document_revisions_saved_by_fkey;
ALTER TABLE uploads DROP CONSTRAINT uploads_owner_id_fkey;
ALTER TABLE images DROP CONSTRAINT images_owner_id_fkey;
ALTER TABLE page_shares DROP CONSTRAINT page_shares_added_by_fkey;

CREATE TABLE people (
    id         uuid        PRIMARY KEY,
    email      text        NOT NULL,
    name       text,
    picture    text,
    status     text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    updated_at timestamptz NOT NULL DEFAULT now()
);

INSERT INTO people (id, email, name, updated_at) SELECT id, email, display_name, created_at FROM users;

DROP TABLE users;
