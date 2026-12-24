-- Apps as packages of BUI screens, and what is installed where (mosaic/docs/apps.md, ADR-0050).

-- What the store knows. The bucket is written from here (`mosaic.packages` on the bus).
CREATE TABLE apps (
    id           text PRIMARY KEY CHECK (id ~ '^[a-z][a-z0-9_]{0,14}$'),
    name         text NOT NULL,
    summary      text NOT NULL,
    -- Flashed with the firmware: updated through the bucket like the others, but never installed or removed.
    system       boolean NOT NULL,
    version      integer NOT NULL CHECK (version > 0),
    api          integer NOT NULL CHECK (api > 0),
    permissions  text[] NOT NULL,
    -- Exactly what devices download, and its icon for everything that is not a device.
    package      text NOT NULL,
    icon         bytea NOT NULL,
    published_at timestamptz NOT NULL DEFAULT now(),
    -- Set when it is taken out of the store: devices remove it.
    withdrawn_at timestamptz
);

-- The apps a device should have. The device follows this list, and says which versions it runs.
CREATE TABLE installs (
    device_id    uuid NOT NULL REFERENCES devices ON DELETE CASCADE,
    app_id       text NOT NULL REFERENCES apps,
    -- Who installed it: apps do not pass to a device's next owner.
    user_id      uuid NOT NULL,
    installed_at timestamptz NOT NULL DEFAULT now(),
    -- As last reported by the device; null until it has the app.
    version      integer,
    PRIMARY KEY (device_id, app_id)
);
CREATE INDEX installs_app ON installs (app_id);
