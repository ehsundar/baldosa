-- ADR-0034: one bus, topics `<app>.<event>`. The store's grant events are `store.grant.issued` and
-- `store.grant.revoke_requested`; the rows already recorded are renamed with them.
ALTER TABLE grant_events DROP CONSTRAINT grant_events_topic_check;
UPDATE grant_events SET topic = 'store.' || topic WHERE topic NOT LIKE 'store.%';
ALTER TABLE grant_events ADD CONSTRAINT grant_events_topic_check
    CHECK (topic IN ('store.grant.issued', 'store.grant.revoke_requested'));
