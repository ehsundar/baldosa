-- The bodies of deleted tasks are deleted in the CMS through the bus (ADR-0041): the deleting
-- transaction publishes todos.task-body.delete, and the bus retries and dead-letters it. The
-- cms_deletions queue, its trigger and the sweep's index go. Documents still listed are not carried
-- over (there are no real users yet; the CMS keeps them until deleted there).

DROP TRIGGER tasks_body_deleted ON tasks;
DROP FUNCTION tasks_body_deleted();
DROP TABLE cms_deletions;
DROP INDEX tasks_body_pending;
