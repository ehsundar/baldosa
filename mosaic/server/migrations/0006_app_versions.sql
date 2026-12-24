-- Every version of every app, uploaded by a release and offered when an admin says so (mosaic/docs/apps.md §8, ADR-0060).

CREATE TABLE app_versions (
    app_id      text NOT NULL REFERENCES apps,
    version     integer NOT NULL CHECK (version > 0),
    -- What it is written in: screens in JSON, or C.
    kind        text NOT NULL CHECK (kind IN ('json', 'c')),
    name        text NOT NULL,
    summary     text NOT NULL,
    -- What it needs of the device: `api` of system.json for JSON, BOX_API for C.
    api         integer NOT NULL CHECK (api > 0),
    -- C needs none: it can do anything.
    permissions text[] NOT NULL,
    -- Exactly what devices download, and the icon as a PNG for everything that is not a device.
    package     bytea NOT NULL,
    icon        bytea NOT NULL,
    -- Where it was built from: a commit, or empty.
    source      text NOT NULL,
    uploaded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (app_id, version)
);

INSERT INTO app_versions (app_id, version, kind, name, summary, api, permissions, package, icon, source, uploaded_at)
SELECT id, version, 'json', name, summary, api, permissions, convert_to(package, 'UTF8'), icon, '', published_at
  FROM apps;

-- `version` becomes the one that is offered: null before the first time, and once it is withdrawn.
ALTER TABLE apps
    ALTER COLUMN version DROP NOT NULL,
    ALTER COLUMN published_at DROP NOT NULL,
    ALTER COLUMN published_at DROP DEFAULT,
    -- The admin who chose it; null from the command line.
    ADD COLUMN published_by uuid;
UPDATE apps SET version = NULL, published_at = NULL WHERE withdrawn_at IS NOT NULL;
ALTER TABLE apps
    DROP COLUMN name,
    DROP COLUMN summary,
    DROP COLUMN api,
    DROP COLUMN permissions,
    DROP COLUMN package,
    DROP COLUMN icon,
    DROP COLUMN withdrawn_at,
    ADD FOREIGN KEY (id, version) REFERENCES app_versions (app_id, version),
    ADD CHECK ((version IS NULL) = (published_at IS NULL));
