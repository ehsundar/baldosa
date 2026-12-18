-- One bus for every app (ADR-0034): schema `bus` is shared, so what belongs to an app says so.
--   - Subscriptions and schedules belong to the app that declares them; their names are `<app>.<name>`.
--   - A topic is `<app>.<event>`, published only by that app; `app` on a message is its first segment.
-- The tables of a new database are empty; there is nothing to carry over (the owner, 2026-12-18).

ALTER TABLE bus.subscriptions
    ADD COLUMN app text NOT NULL CHECK (app ~ '^[a-z0-9_-]+$'),
    ADD CONSTRAINT subscriptions_name_owned CHECK (starts_with(name, app || '.'));
CREATE INDEX subscriptions_app ON bus.subscriptions (app, name);

ALTER TABLE bus.schedules
    ADD COLUMN app text NOT NULL CHECK (app ~ '^[a-z0-9_-]+$'),
    ADD CONSTRAINT schedules_name_owned CHECK (starts_with(name, app || '.')),
    ADD CONSTRAINT schedules_topic_owned CHECK (starts_with(topic, app || '.'));
DROP INDEX bus.schedules_due;
CREATE INDEX schedules_due ON bus.schedules (app, next_run_at) WHERE NOT paused AND next_run_at IS NOT NULL;

ALTER TABLE bus.messages ADD COLUMN app text GENERATED ALWAYS AS (split_part(topic, '.', 1)) STORED;
CREATE INDEX messages_app ON bus.messages (app, published_at DESC);
