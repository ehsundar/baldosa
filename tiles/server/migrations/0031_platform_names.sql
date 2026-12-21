-- People have one name, the platform's (ADR-0043): tiles no longer keeps a display name of its own.
-- `people.display_name` is what to show: the platform name, else the email's local part (the same rule
-- as bui_server::gateway::display_name).
--
-- Additive on purpose: `members.display_name` stays, unread, with a default, so the previous binary keeps
-- working after this migration. A later release drops it.

-- Rows copied from `users` in 0028 have no name yet; what members showed until now stands in until
-- identity's next event or their next write.
UPDATE people p SET name = m.display_name
  FROM members m
 WHERE m.user_id = p.id AND p.name IS NULL;

ALTER TABLE people ADD COLUMN display_name text NOT NULL
    GENERATED ALWAYS AS (COALESCE(NULLIF(btrim(name), ''), split_part(email, '@', 1))) STORED;

ALTER TABLE members ALTER COLUMN display_name SET DEFAULT 'Member';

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
    COALESCE(p.display_name, 'Member')        AS owner_display_name,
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
