-- Code names (ADR-0038): the spaces `baldosa` and `finexito` become `tiles` and `todos`, mounted at
-- /tiles and /todos, and so do the templates named after them (`tiles.ad`, `todos.task-body`) and the
-- messaging copy of `tiles.rental-expiring`. Each space is copied, its pages and documents moved, the old
-- row dropped.
INSERT INTO spaces (id, name, description, base_path, mounted, created_at)
SELECT 'tiles', name, replace(description, '/baldosa/', '/tiles/'), '/tiles', mounted, created_at
FROM spaces WHERE id = 'baldosa'
ON CONFLICT (id) DO NOTHING;
INSERT INTO spaces (id, name, description, base_path, mounted, created_at)
SELECT 'todos', name, replace(description, '/finexito/', '/todos/'), '/todos', mounted, created_at
FROM spaces WHERE id = 'finexito'
ON CONFLICT (id) DO NOTHING;

UPDATE pages SET space_id = 'tiles' WHERE space_id = 'baldosa';
UPDATE pages SET space_id = 'todos' WHERE space_id = 'finexito';
UPDATE documents SET space = 'tiles' WHERE space = 'baldosa';
UPDATE documents SET space = 'todos' WHERE space = 'finexito';
DELETE FROM spaces WHERE id IN ('baldosa', 'finexito');

UPDATE documents SET template = 'tiles.' || substr(template, length('baldosa.') + 1)
WHERE template LIKE 'baldosa.%';
UPDATE documents SET template = 'todos.' || substr(template, length('finexito.') + 1)
WHERE template LIKE 'finexito.%';
UPDATE documents SET external_ref = 'message:tiles.' || substr(external_ref, length('message:baldosa.') + 1)
WHERE external_ref LIKE 'message:baldosa.%';
UPDATE documents SET external_ref = 'message:todos.' || substr(external_ref, length('message:finexito.') + 1)
WHERE external_ref LIKE 'message:finexito.%';
