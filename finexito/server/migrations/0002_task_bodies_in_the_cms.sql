-- Task descriptions are CMS documents (ADR-0029, docs/22-content-templates.md §2.2): template
-- `finexito.task-body`, one per task, owned by the task's owner. `description` stays as Finexito's
-- projection of it (search, previews, offline); the CMS holds the document.
--
-- Start fresh (decision log): earlier descriptions are dropped.

UPDATE tasks SET description = '' WHERE description <> '';

-- The task's body document in the CMS, once created.
ALTER TABLE tasks ADD COLUMN body_document uuid UNIQUE;
-- The CMS document version `description` reflects: older events are ignored.
ALTER TABLE tasks ADD COLUMN body_version int NOT NULL DEFAULT 0;
-- `description` was edited here and is not in the CMS yet (`task-body.sync` on the bus). While set,
-- events from the CMS do not overwrite it.
ALTER TABLE tasks ADD COLUMN body_pending boolean NOT NULL DEFAULT false;
CREATE INDEX tasks_body_pending ON tasks (updated_at) WHERE body_pending;

-- Body documents of deleted tasks (however they went: a project's deletion cascades), deleted from
-- the CMS by `task-bodies-sweep`.
CREATE TABLE cms_deletions (
    document_id uuid        PRIMARY KEY,
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE FUNCTION tasks_body_deleted() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO cms_deletions (document_id) VALUES (OLD.body_document)
    ON CONFLICT (document_id) DO NOTHING;
    RETURN NULL;
END;
$$;

CREATE TRIGGER tasks_body_deleted
    AFTER DELETE ON tasks
    FOR EACH ROW WHEN (OLD.body_document IS NOT NULL)
    EXECUTE FUNCTION tasks_body_deleted();
