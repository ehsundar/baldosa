-- Message wording (docs/23-messaging.md §5, ADR-0030): the `messaging` space holds the `messaging.copy`
-- documents, one per message template. They belong to no person (editors write them in the admin
-- screens), so owner_id becomes optional, and each names its message template with external_ref
-- (`message:<template id>`), unique per CMS template. The space is not mounted: nothing is shown
-- inside Messaging; it receives the fields with `document.saved`.
INSERT INTO spaces (id, name, description, base_path, mounted) VALUES
    ('messaging', 'Messaging', 'The wording of messages (messaging.copy documents), written in the admin screens.', '/messaging', false)
ON CONFLICT (id) DO NOTHING;

-- Only templates with `create = "editor"` may leave it empty (the code checks; SQL cannot see templates).
ALTER TABLE documents ALTER COLUMN owner_id DROP NOT NULL;

-- The document's name in the app that uses it (`message:platform.invitation`), sent with its events.
ALTER TABLE documents ADD COLUMN external_ref text
    CHECK (external_ref IS NULL OR (length(external_ref) BETWEEN 1 AND 200 AND external_ref !~ '\s'));

CREATE UNIQUE INDEX documents_external_ref ON documents (template, external_ref)
    WHERE external_ref IS NOT NULL;
