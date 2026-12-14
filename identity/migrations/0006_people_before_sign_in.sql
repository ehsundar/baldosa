-- People before they sign in (ADR-0031, docs/23-messaging.md §11a). A person may be created by email
-- alone (an admin's Invite, an app with `create_people`), so messages and app records point at their id
-- from the first contact; their first sign-in with that verified email claims the row.
--
--   origin            why the row exists: `sign_in` (the person signed in), `invited` (someone asked),
--                     `imported` (from a list whose consent was recorded elsewhere)
--   created_by_app    the app that asked (`platform` for the admin site and the CLI), NULL for sign-ins
--   created_by_user   the person who asked, when one did
--   first_sign_in_at  NULL until the first sign-in: such people have no identities and no sessions
ALTER TABLE users
    ADD COLUMN origin           text        NOT NULL DEFAULT 'sign_in'
                                            CHECK (origin IN ('sign_in', 'invited', 'imported')),
    ADD COLUMN created_by_app   text,
    ADD COLUMN created_by_user  uuid        REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN first_sign_in_at timestamptz;

-- Everyone so far came in by signing in.
UPDATE users SET first_sign_in_at = COALESCE(last_sign_in_at, created_at);

-- The per-app daily cap on creating people, and erasing people who never came.
CREATE INDEX users_created_by_app_idx ON users (created_by_app, created_at) WHERE created_by_app IS NOT NULL;
CREATE INDEX users_never_signed_in_idx ON users (created_at) WHERE first_sign_in_at IS NULL;
