-- World bounds, their change history and per-chunk versions (docs/04-data-model.md,
-- docs/03-grid-and-rendering.md §2 and §5, docs/13-published-content.md).

-- Exactly one row (id = 1), created at start-up from `[world]` config if absent. Bounds are inclusive,
-- always contain the origin and only ever grow.
CREATE TABLE world (
    id         int         PRIMARY KEY CHECK (id = 1),
    min_x      int         NOT NULL CHECK (min_x <= 0),
    max_x      int         NOT NULL CHECK (max_x >= 0),
    min_y      int         NOT NULL CHECK (min_y <= 0),
    max_y      int         NOT NULL CHECK (max_y >= 0),
    -- Bumped on every change of the bounds; published as `world_version` in world.json.
    version    bigint      NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- The world never shrinks: an update may only move edges outwards.
CREATE FUNCTION world_never_shrinks() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.min_x > OLD.min_x OR NEW.max_x < OLD.max_x
       OR NEW.min_y > OLD.min_y OR NEW.max_y < OLD.max_y THEN
        RAISE EXCEPTION 'the world never shrinks'
            USING ERRCODE = 'check_violation', CONSTRAINT = 'world_never_shrinks';
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER world_never_shrinks
    BEFORE UPDATE ON world
    FOR EACH ROW EXECUTE FUNCTION world_never_shrinks();

-- Audit trail of world growth. `admin_id` is null when the change came from the CLI
-- (`baldosa tiles admin world grow`), which runs without a signed-in admin.
CREATE TABLE world_changes (
    id         bigserial   PRIMARY KEY,
    admin_id   uuid        REFERENCES users (id) ON DELETE SET NULL,
    before     jsonb       NOT NULL,
    after      jsonb       NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- One row per chunk that has ever held content. `version` is bumped in the same transaction as any
-- change to a tile inside the chunk (INSERT … ON CONFLICT (cx, cy) DO UPDATE SET version = chunks.version + 1).
-- `published_version` / `published_tiles` are written by the publisher after c/{cx}_{cy}/v{n}.json has been
-- stored, so world.json only ever references chunk documents that exist.
CREATE TABLE chunks (
    cx                int    NOT NULL,
    cy                int    NOT NULL,
    version           bigint NOT NULL DEFAULT 1 CHECK (version >= 1),
    published_version bigint CHECK (published_version >= 1 AND published_version <= version),
    published_tiles   int    NOT NULL DEFAULT 0 CHECK (published_tiles >= 0),
    PRIMARY KEY (cx, cy)
);
