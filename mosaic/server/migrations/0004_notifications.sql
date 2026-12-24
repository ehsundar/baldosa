-- Notifications for devices (mosaic/docs/notifications.md, ADR-0053).

-- What devices ask for every now and then. A device keeps nothing, so this is the history as well.
CREATE TABLE notifications (
    -- UUID v7: a random v4 with the time in its first 48 bits, and the version set to 7. PostgreSQL has uuidv7()
    -- only from 18, and one INSERT … SELECT makes the ids of a whole fan-out.
    id         uuid PRIMARY KEY DEFAULT encode(
                   set_bit(set_bit(
                       overlay(uuid_send(gen_random_uuid())
                               placing substring(int8send((extract(epoch FROM clock_timestamp()) * 1000)::bigint) FROM 3)
                               FROM 1 FOR 6),
                       52, 1), 53, 1),
                   'hex')::uuid,
    device_id  uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    -- The person it is for: handed out only while the device is theirs. Null: for the device, whoever owns it.
    user_id    uuid,
    -- The dispatch or bus message it came from, so that the same one twice is one notification.
    request_id uuid NOT NULL,
    -- The app that opens, `home` for the system itself, and where in it. No foreign key: history outlives apps.
    app_id     text NOT NULL,
    route      text NOT NULL CHECK (route LIKE '/%'),
    title      text NOT NULL CHECK (title <> ''),
    body       text NOT NULL,
    sound      text NOT NULL CHECK (sound IN ('notice', 'up', 'down', 'tick', 'none')),
    created_at timestamptz NOT NULL DEFAULT now(),
    -- Not shown by then: never.
    expires_at timestamptz NOT NULL,
    -- As reported by the device.
    shown_at   timestamptz,
    opened_at  timestamptz CHECK (opened_at IS NULL OR shown_at IS NOT NULL),
    UNIQUE (device_id, request_id)
);
-- What a device is still to show.
CREATE INDEX notifications_waiting ON notifications (device_id, created_at, id) WHERE shown_at IS NULL;
