# Runbook · Admin operations

All of these are available in the in-app **Admin** screens (server-driven, so identical on web and iOS) and via the admin CLI (`baldosa admin …`, see [API §4](../06-api.md#4-admin-cli)). Every action is
recorded in the audit log.

## Gift coins to someone

1. Ask them to sign in once (so their account exists).
2. Admin → Users → search by email → **Grant coins**.
3. Enter amount and a memo (e.g. "Welcome, Ana!"). The memo appears in their wallet history.

## Create a voucher

1. Admin → Vouchers → **New voucher**.
2. Choose amount, maximum redemptions, optional expiry. A code like `SOL-TEJA-4821` is generated (or type your own).
3. Share the code. Redemptions are visible on the voucher page; disable it at any time.

Tip: one voucher per group ("family", "work") makes it easy to see who joined from where.

## Grow the world

1. Look at the wall zoomed out and decide which edge(s) need room.
2. Admin → World → **Grow**: enter tile counts for north / south / east / west.
3. Preview shows the new bounds and size; confirm.
4. The publisher republishes `world.json`; open clients pick up the new bounds within ~10 s and re-centre seamlessly.

Notes: growth cannot be undone (the world never shrinks). Grow in modest steps — a fuller wall feels better than an empty one.

From the CLI (available from M1; the in-app screen arrives with M4):

```bash
cd /opt/baldosa && docker compose exec api baldosa admin world            # show bounds and version
cd /opt/baldosa && docker compose exec api baldosa admin world grow --east 8 --south 4
```

Each edge grows by at most `limits.world.grow_per_edge_max` tiles, up to `limits.world.max_width/height`.
The change is recorded in `world_changes` and the running publisher republishes `world.json`.

## Hide a listing (moderation)

1. Open the tile → **Admin: hide**, or Admin → Reports → open report → **Hide listing**.
2. The listing's bucket objects are deleted and purged from Cloudflare's cache, and the chunk is republished. The tile shows as empty to everyone except the owner, who sees "Hidden by moderator".
3. Optionally cancel the rental with refund (Admin → Rentals → **Cancel**).

## Suspend a user

Admin → Users → **Suspend**. Their sessions are revoked, listings hidden, and they cannot sign in.
Reactivation restores sign-in; listings must be unhidden individually.

## Emergency: take the site read-only

Set `READ_ONLY=true` in `/opt/baldosa/.env` and run:

```bash
cd /opt/baldosa && docker compose up -d api
```

All mutations return `503 read_only`; browsing keeps working.

## The bucket looks wrong or stale

Check the publisher queue, then restore or rebuild if needed (both are safe to run at any time; they only
write objects derived from the database and never rewrite an existing immutable key):

```bash
cd /opt/baldosa && docker compose exec api baldosa admin publish --status
```

Objects missing from the bucket (deleted by accident): write back only what is missing.

```bash
cd /opt/baldosa && docker compose exec api baldosa admin publish --restore-missing
```

Everything must be regenerated (document schema change, new BUI major version, database restore):
every chunk and tile detail is republished under a new version.

```bash
cd /opt/baldosa && docker compose exec api baldosa admin publish --all
```
