-- Baldosa keeps no users table (ADR-0037, tiles/docs/auth.md): the caller comes from the gateway's
-- headers on every request, admins are whoever has the platform permission `baldosa.admin.view`, and
-- the columns that name a person are plain platform user ids. Two small tables replace `users`:
--
-- * `members`: what only Baldosa knows about a person (the display name they chose here, Baldosa's own
--   suspension). Written on the member's first request together with the welcome bonus, so the bonus
--   is given once per person.
-- * `people`: who people are (email, name, picture, platform status), a cache filled by identity's
--   events (`tiles.people`) and by people's own writes, for owners' avatars and admin screens.

ALTER TABLE world_changes DROP CONSTRAINT world_changes_admin_id_fkey;
ALTER TABLE images DROP CONSTRAINT images_owner_id_fkey;
ALTER TABLE listings DROP CONSTRAINT listings_owner_id_fkey;
ALTER TABLE audit_log DROP CONSTRAINT audit_log_actor_id_fkey;
ALTER TABLE action_idempotency DROP CONSTRAINT action_idempotency_user_id_fkey;
ALTER TABLE rentals DROP CONSTRAINT rentals_renter_id_fkey;
ALTER TABLE reports DROP CONSTRAINT reports_reporter_id_fkey;
ALTER TABLE reports DROP CONSTRAINT reports_resolved_by_fkey;
ALTER TABLE pass_grants DROP CONSTRAINT pass_grants_user_id_fkey;
ALTER TABLE wallet_holds DROP CONSTRAINT wallet_holds_user_id_fkey;
ALTER TABLE wallet_attention DROP CONSTRAINT wallet_attention_resolved_by_fkey;

CREATE TABLE members (
    user_id      uuid        PRIMARY KEY,
    -- The name shown on the member's tiles; starts as the platform name (else the email's local part)
    -- and belongs to the member from then on (`profile.update`). Capped by limits.text.display_name_max.
    display_name text        NOT NULL,
    -- Suspended in Baldosa by a Baldosa admin: acts as a visitor, tiles leave the wall.
    suspended_at timestamptz,
    suspended_by uuid,
    created_at   timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE people (
    id         uuid        PRIMARY KEY,
    email      text        NOT NULL,
    name       text,
    picture    text,
    status     text        NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'suspended')),
    updated_at timestamptz NOT NULL DEFAULT now()
);
-- The admin CLI finds people by email.
CREATE INDEX people_email_lower_idx ON people (lower(email));

INSERT INTO members (user_id, display_name, suspended_at, created_at)
SELECT id, display_name, CASE WHEN status = 'suspended' THEN now() END, created_at FROM users;
INSERT INTO people (id, email, picture, updated_at) SELECT id, email, avatar_url, created_at FROM users;

-- Live tiles: the owner must be neither suspended in Baldosa nor on the platform (as far as the cache
-- knows); the avatar is the platform picture, when it is an https URL.
CREATE OR REPLACE VIEW public_tiles AS
SELECT
    r.x,
    r.y,
    l.id                                      AS listing_id,
    l.rev,
    l.published_rev,
    l.title,
    l.description,
    l.link_url,
    l.contact,
    COALESCE(l.accent_color, i0.accent_color) AS accent,
    i0.id                                     AS tile_image_id,
    ARRAY(
        SELECT li.image_id
        FROM listing_images li
        JOIN images i ON i.id = li.image_id AND i.status = 'ready'
        WHERE li.listing_id = l.id
        ORDER BY li.position
    )                                         AS image_ids,
    m.display_name                            AS owner_display_name,
    CASE WHEN lower(p.picture) LIKE 'https://%' THEN p.picture END AS owner_avatar_url,
    upper(r.period)                           AS rented_until
FROM rentals r
JOIN world w            ON r.x BETWEEN w.min_x AND w.max_x AND r.y BETWEEN w.min_y AND w.max_y
JOIN listings l         ON l.id = r.listing_id AND l.moderation = 'visible'
JOIN members m          ON m.user_id = l.owner_id AND m.suspended_at IS NULL
LEFT JOIN people p      ON p.id = l.owner_id
JOIN listing_images li0 ON li0.listing_id = l.id AND li0.position = 0
JOIN images i0          ON i0.id = li0.image_id AND i0.status = 'ready'
WHERE r.status = 'active' AND r.period @> now()
  AND p.status IS DISTINCT FROM 'suspended';

DROP TABLE users;
