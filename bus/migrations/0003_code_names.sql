-- Code names (ADR-0038): Finexito's app on the bus is `todos`, so its subscriptions, schedules and topics
-- (`finexito.*`) become `todos.*`. (Baldosa's app was already `tiles` on the bus.) Deliveries point at
-- subscriptions by name, so the key is moved with the foreign key set aside.
ALTER TABLE bus.deliveries DROP CONSTRAINT deliveries_subscription_fkey;
UPDATE bus.subscriptions
SET name = 'todos.' || substr(name, length('finexito.') + 1), app = 'todos'
WHERE app = 'finexito';
UPDATE bus.subscriptions SET pattern = 'todos.' || substr(pattern, length('finexito.') + 1)
WHERE pattern LIKE 'finexito.%';
UPDATE bus.deliveries SET subscription = 'todos.' || substr(subscription, length('finexito.') + 1)
WHERE subscription LIKE 'finexito.%';
ALTER TABLE bus.deliveries ADD CONSTRAINT deliveries_subscription_fkey
    FOREIGN KEY (subscription) REFERENCES bus.subscriptions (name) ON DELETE CASCADE;

UPDATE bus.schedules
SET name = 'todos.' || substr(name, length('finexito.') + 1),
    topic = 'todos.' || substr(topic, length('finexito.') + 1),
    app = 'todos'
WHERE app = 'finexito';
UPDATE bus.messages SET topic = 'todos.' || substr(topic, length('finexito.') + 1) WHERE topic LIKE 'finexito.%';
