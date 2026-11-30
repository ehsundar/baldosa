-- What the public wall shows: one row per occupied tile, read by the publisher only
-- (docs/13-published-content.md §3). Keeping occupancy in one view means M4 changes this definition
-- (active rentals instead of seed_placements) and nothing else.
--
-- A tile is shown when its listing is visible, its owner is active, it lies inside the world, and its
-- tile image (position 0) is ready. `image_ids` lists the ready images in position order.
CREATE VIEW public_tiles AS
SELECT
    p.x,
    p.y,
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
    u.display_name                            AS owner_display_name,
    u.avatar_url                              AS owner_avatar_url,
    NULL::timestamptz                         AS rented_until
FROM seed_placements p
JOIN world w            ON p.x BETWEEN w.min_x AND w.max_x AND p.y BETWEEN w.min_y AND w.max_y
JOIN listings l         ON l.id = p.listing_id AND l.moderation = 'visible'
JOIN users u            ON u.id = l.owner_id AND u.status = 'active'
JOIN listing_images li0 ON li0.listing_id = l.id AND li0.position = 0
JOIN images i0          ON i0.id = li0.image_id AND i0.status = 'ready';
