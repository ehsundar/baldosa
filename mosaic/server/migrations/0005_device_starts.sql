-- When each device was up (mosaic/docs/boot.md, ADR-0055).

-- One row for each start that the server heard of. The device's polling moves `seen_at`, so a row is the time it was up.
CREATE TABLE device_starts (
    id             uuid PRIMARY KEY,
    device_id      uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    model          text NOT NULL,
    firmware       text NOT NULL,
    api            integer NOT NULL,
    reason         text NOT NULL CHECK (reason IN ('power_on', 'restart', 'update', 'crash', 'other')),
    -- A version of the system that did not work, so the one before is back.
    failed_update  text,
    started_at     timestamptz NOT NULL DEFAULT now(),
    seen_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX device_starts_device ON device_starts (device_id, started_at DESC);
CREATE INDEX device_starts_age ON device_starts (seen_at);
