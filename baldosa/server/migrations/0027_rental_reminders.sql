-- Rental reminders (docs/05-coins-and-rentals.md §6, docs/23-messaging.md §15d): the `rentals-remind`
-- schedule asks messaging for `baldosa.rental-expiring` once per paid period end. `reminded_until` is the
-- period end the renter was last reminded of: a renewal moves the end, so the next one is reminded
-- again, and a second pass over the same end finds nothing to do.
ALTER TABLE rentals ADD COLUMN reminded_until timestamptz;

-- The schedule's scan: active rentals by the end of their paid period.
CREATE INDEX rentals_active_end_idx ON rentals (upper(period)) WHERE status = 'active';
