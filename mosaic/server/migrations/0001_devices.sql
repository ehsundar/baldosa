-- Devices and pairing (mosaic/docs/pairing.md, ADR-0049).

-- One row per piece of hardware, for ever: `hardware_id` is burnt into the chip. It has room for one owner,
-- which is what keeps a device from belonging to two people.
CREATE TABLE devices (
    id           uuid PRIMARY KEY,
    hardware_id  text NOT NULL UNIQUE CHECK (hardware_id ~ '^[0-9a-f]{12}$'),
    -- SHA-256 of the secret the device made for itself.
    secret_hash  bytea NOT NULL CHECK (octet_length(secret_hash) = 32),
    -- Shown on the device and typed on the website.
    code         text NOT NULL UNIQUE CHECK (code ~ '^[A-Z2-9]{8}$'),
    name         text NOT NULL,
    firmware     text NOT NULL DEFAULT '',
    -- The platform user it is paired with, and the session identity issued for it.
    owner_id     uuid,
    session_id   uuid,
    paired_at    timestamptz,
    created_at   timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((owner_id IS NULL) = (session_id IS NULL) AND (owner_id IS NULL) = (paired_at IS NULL))
);
CREATE INDEX devices_owner ON devices (owner_id) WHERE owner_id IS NOT NULL;
CREATE INDEX devices_unpaired ON devices (last_seen_at) WHERE owner_id IS NULL;

-- A pairing someone started on the website and has not finished on the device. At most one per device.
CREATE TABLE pairings (
    device_id  uuid PRIMARY KEY REFERENCES devices ON DELETE CASCADE,
    user_id    uuid NOT NULL,
    -- Shown to that person. Worth nothing without the device's secret, and soon expired, so not hashed.
    digits     text NOT NULL CHECK (digits ~ '^[0-9]{6}$'),
    attempts   integer NOT NULL DEFAULT 0,
    expires_at timestamptz NOT NULL
);
