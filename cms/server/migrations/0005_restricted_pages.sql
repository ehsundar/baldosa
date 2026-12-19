-- Restricted pages, shared with named people (cms/docs/shared-pages-and-print.md §1, ADR-0035).
-- Visibility and shares are live settings of the page, not part of its draft or revisions.

-- `public`: anyone may read the published page. `restricted`: only editors and the people in
-- `page_shares`; never listed (blog, embeds).
ALTER TABLE pages
    ADD COLUMN visibility text NOT NULL DEFAULT 'public'
        CHECK (visibility IN ('public', 'restricted'));

-- Who a page is shared with: platform user ids from identity (`POST /internal/users`, ADR-0031). No
-- foreign key: the person may never have signed in here, and identity's schema is not ours (ADR-0034).
-- `identity.user.erased` deletes their rows.
CREATE TABLE page_shares (
    page_id  uuid        NOT NULL REFERENCES pages (id) ON DELETE CASCADE,
    user_id  uuid        NOT NULL,
    -- As the editor typed it (lower-cased), shown to editors only.
    email    text        NOT NULL CHECK (email <> ''),
    added_by uuid        REFERENCES users (id),
    added_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (page_id, user_id)
);

CREATE INDEX page_shares_user_idx ON page_shares (user_id);
