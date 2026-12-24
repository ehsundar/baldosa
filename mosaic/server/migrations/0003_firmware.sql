-- Versions of the device's own system (mosaic/docs/firmware.md, ADR-0051).

-- One row per release, for ever; the images are in the bucket. Devices are offered the highest version that is
-- not withdrawn: `latest.json` in the bucket is written from here (`mosaic.firmware` on the bus).
CREATE TABLE firmware (
    version      integer PRIMARY KEY CHECK (version > 0),
    -- Of the image, signature included.
    size         integer NOT NULL CHECK (size > 0),
    sha256       bytea NOT NULL CHECK (octet_length(sha256) = 32),
    -- What is new, for people.
    notes        text NOT NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    withdrawn_at timestamptz
);
