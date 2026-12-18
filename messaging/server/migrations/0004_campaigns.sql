-- Step 6, campaigns (docs/23-messaging.md §9, §10): one template sent by an admin to many people,
-- fanned out on the bus a page of the audience at a time.

CREATE TABLE campaigns (
    id            uuid        PRIMARY KEY,                   -- v7
    name          text        NOT NULL,                      -- for the admin only
    template      text        NOT NULL,
    params        jsonb       NOT NULL DEFAULT '{}',         -- one set for everyone
    -- {"kind": "ids"} (campaign_recipients), {"kind": "role", "role": "member"}, {"kind": "everyone"},
    -- {"kind": "imported"} (people an import created who never signed in)
    audience      jsonb       NOT NULL,
    status        text        NOT NULL DEFAULT 'draft'
                              CHECK (status IN ('draft', 'scheduled', 'running', 'paused', 'done', 'cancelled')),
    scheduled_at  timestamptz,
    -- Where the fan-out stands: the last user id requested (ids in order), and how many times it was
    -- (re)started, so a resumed page is a new bus message.
    cursor        uuid,
    generation    int         NOT NULL DEFAULT 0,
    requested     int         NOT NULL DEFAULT 0,          -- messages requested so far
    created_by    uuid        NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    started_at    timestamptz,
    finished_at   timestamptz
);
CREATE INDEX campaigns_recent ON campaigns (created_at DESC);

-- An audience of explicit user ids (pasted in the admin), in id order for paging.
CREATE TABLE campaign_recipients (
    campaign_id uuid NOT NULL REFERENCES campaigns (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL,
    PRIMARY KEY (campaign_id, user_id)
);

-- Messages a campaign requested (null for every other message), and admins' tests (marked [test],
-- sent to the admin whatever their preferences).
ALTER TABLE messages
    ADD COLUMN campaign_id uuid REFERENCES campaigns (id) ON DELETE SET NULL,
    ADD COLUMN test        boolean NOT NULL DEFAULT false;
CREATE INDEX messages_campaign ON messages (campaign_id) WHERE campaign_id IS NOT NULL;
