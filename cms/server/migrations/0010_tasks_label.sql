-- The task manager is called Tasks now (it was Finexito): the label of its space, which stays `todos`.
UPDATE spaces SET name = 'Tasks' WHERE id = 'todos' AND name = 'Finexito';
UPDATE spaces SET description = replace(description, 'Finexito', 'Tasks') WHERE id = 'todos';
