-- Where each listing is placed, whatever its visibility (docs/13-published-content.md §5.1).
-- `public_tiles` only shows what is on the wall; writers also need the tiles of listings that are
-- hidden, whose owner is suspended or whose tile image is not ready, to know which chunks a change
-- touches. Like `public_tiles`, M4 redefines this view over active rentals and nothing else changes.
CREATE VIEW listing_tiles AS
SELECT p.x, p.y, p.listing_id
FROM seed_placements p;
