-- Code names (ADR-0038): templates are named after their app, so `baldosa.*` becomes `tiles.*` and
-- `finexito.*` becomes `todos.*`; the apps that asked and own inbox items follow.
UPDATE copies    SET template = 'tiles.' || substr(template, length('baldosa.') + 1) WHERE template LIKE 'baldosa.%';
UPDATE copies    SET template = 'todos.' || substr(template, length('finexito.') + 1) WHERE template LIKE 'finexito.%';
UPDATE messages  SET template = 'tiles.' || substr(template, length('baldosa.') + 1) WHERE template LIKE 'baldosa.%';
UPDATE messages  SET template = 'todos.' || substr(template, length('finexito.') + 1) WHERE template LIKE 'finexito.%';
UPDATE campaigns SET template = 'tiles.' || substr(template, length('baldosa.') + 1) WHERE template LIKE 'baldosa.%';
UPDATE campaigns SET template = 'todos.' || substr(template, length('finexito.') + 1) WHERE template LIKE 'finexito.%';
UPDATE messages    SET app = 'tiles' WHERE app = 'baldosa';
UPDATE messages    SET app = 'todos' WHERE app = 'finexito';
UPDATE inbox_items SET app = 'tiles' WHERE app = 'baldosa';
UPDATE inbox_items SET app = 'todos' WHERE app = 'finexito';
