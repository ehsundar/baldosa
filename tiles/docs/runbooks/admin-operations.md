# Runbook · Admin operations

All of these are available on the **admin site** at `https://baldosa.app/admin/` (Baldosa's section;
[Admin site](../../../admin/docs/admin.md)), in Baldosa's own Admin screens (server-driven, so identical on web and iOS) and via the admin CLI (`baldosa tiles admin …`, see [API §4](../api.md#4-admin-cli)). Every action is
recorded in the audit log.

> **Coins live in the platform wallet** (ADR-0028). Baldosa grants coins into it; **vouchers**, balances and
> coin history are the store's (store admin → Wallet; members use `/store/wallet`).

## Gift coins to someone

1. Ask them to sign in once (so their account exists).
2. Admin → Users → search by email → **Grant coins**.
3. Enter amount (up to `limits.coins.admin_grant_max`) and a memo (e.g. "Welcome, Ana!"). The memo appears in
   their wallet history in the store. Coins have no cash value.

From the CLI (a retried command with the same `--idempotency-key` is a no-op):

```bash
platform run tiles admin grant --email ana@example.com --amount 200 --memo "Welcome, Ana!"
```

Both grant through the wallet (`POST /internal/wallet/grants`); if the store is unreachable the grant fails
with nothing granted: retry later with the same key.

## Create a voucher

Store admin → Wallet → **Vouchers** ([Store §10](../../../store/docs/store.md#10-admin)). Members redeem codes in their
wallet at `/store/wallet` (Baldosa's wallet screen links there). Codes made in Baldosa before the move keep
working there.

Everyone gets 30 coins on their first visit after signing in (`coins.welcome_bonus`). People who joined before
2026-12-28 did not: grant them coins by hand, or hand out a voucher.

Tip: one voucher per group ("family", "work") makes it easy to see who joined from where.

## Grow the world

1. Look at the wall zoomed out and decide which edge(s) need room.
2. Admin → World → **Grow**: enter tile counts for north / south / east / west.
3. Preview shows the new bounds and size; confirm.
4. The publisher republishes `world.json`; open clients pick up the new bounds within ~10 s and re-centre seamlessly.

Notes: growth cannot be undone (the world never shrinks). Grow in modest steps — a fuller wall feels better than an empty one.

From the CLI (the in-app screen previews the new bounds before you confirm):

```bash
platform run tiles admin world            # show bounds and version
platform run tiles admin world grow --east 8 --south 4
platform run tiles admin samples put     # sample tiles on a new wall (samples.md); `remove` takes them away
```

Each edge grows by at most `limits.world.grow_per_edge_max` tiles, up to `limits.world.max_width/height`.
The change is recorded in `world_changes` and the running publisher republishes `world.json`.

## Take a picture off the wall (moderation)

1. Open the tile → **Take it off the wall**, or Admin → Reports → the report → **Take it off the wall**. Say why: the owner reads it, by email too.
2. The listing's bucket objects are deleted and purged from Cloudflare's cache, and the chunk is republished. The tile shows as a plain taken square; its owner sees why and what they can do. Its days wait, for at most 60 days.
3. This resolves the listing's open reports. **Put it back on the wall**, on the tile itself (or `baldosa tiles admin listing unhide <id>`), brings
   it back under a new revision, with the days it had. "Look again" arrives in Admin → Messaging → **Write to us**, with the tile named. A report that
   needs nothing: **It's fine, leave it up**.
4. Cancelling a rental with refund is not built yet.

From the CLI:

```bash
platform run tiles admin listing hide <listing_id>
platform run tiles admin listing unhide <listing_id>
```

## Rentals that ended

The sweeper (a bus schedule inside `serve`, `rentals-sweep`) moves rentals whose paid period ended into
their grace window (the tile leaves the wall at once in any case) and expires them after
`pricing.grace_days`. Its runs, retries and failures are in the admin site under Baldosa → Bus, where a
failed run can be retried and the schedule paused or run now. To run one pass by hand:

```bash
platform run tiles admin sweep
```

## Rentals whose coins could not be collected (wallet attention)

Only in `store` mode. A rental pays with a hold in the wallet, captured by the bus right after the rental is
written. If the capture fails for good (the store released the hold first, for example after an outage
longer than its 10-minute hold expiry), the tile stays rented but the coins were not collected. You see it:

- Admin → **Wallet** → *Needs attention*: rental or renewal, coins, reason, user and rental ids;
- Admin → Bus → deliveries, status *dead*, subscription `wallet-capture`;
- the audit log (`wallet.capture_failed`) and the server log (`WALLET ATTENTION`).

Holds whose capture died without a trace (a lost lease, a handler timeout) are found by the
`wallet-reconcile` schedule once they are older than the hold TTL, and show up here the same way.

Decide what to do (ask the member to pay again, cancel the rental, or let it go), then **Resolve** the row.
If the reason is *Every capture attempt failed* (the store was unreachable) and the hold may still be alive,
**Retry** the dead delivery in Bus first: a successful capture settles it, then resolve.

## Suspend a user

Admin → Users → open the user → **Suspend**. Their sessions are revoked, their tiles leave the wall, and they
cannot sign in. **Reactivate** restores sign-in and puts their tiles back (moderation-hidden listings stay
hidden). You cannot suspend yourself. CLI:

```bash
platform run tiles admin user suspend ana@example.com
platform run tiles admin user reactivate ana@example.com   # alias: reinstate
platform run tiles admin user show ana@example.com
```

A suspension takes effect on the member's next request (Baldosa reads the member row on every request; there
is no cache). Roles are not changed here: admins are whoever has the platform permission `tiles.admin.*`
(`platform run identity admin grant <email> tiles.admin`; ADR-0037).

## Check the books

The coin ledger is the store's: its admin's Wallet overview runs the ledger check (`GET
/internal/wallet/check`). Admin → Audit log lists every grant, suspension and moderation in Baldosa (the CLI
shows as "CLI"); Admin → Wallet lists rentals whose hold could not be captured.

## Emergency: take the site read-only

There is no read-only switch yet. Tiles runs in the one process with every other app (ADR-0040), so either
stop them all:

```bash
systemctl stop baldosa
```

or take only tiles out: drop `"tiles"` from `[serve] apps` in `/etc/baldosa/production.toml` and
`systemctl restart baldosa` (the next `platform config` puts Git's file back). The wall keeps loading and
browsing from the bucket; everything that writes fails until it starts again.

## The bucket looks wrong or stale

Check the publisher in the admin site's Bus section (subscription `tiles.publisher`: what is waiting,
failing or dead; replay a dead delivery there once its cause is fixed). Then restore or rebuild if needed
(both are safe to run at any time; they only write objects derived from the database and never rewrite an
existing immutable key).

Objects missing from the bucket (deleted by accident): write back only what is missing.

```bash
platform run tiles admin publish --restore-missing
```

Everything must be regenerated (document schema change, new BUI major version, database restore):
every chunk and tile detail is republished under a new version.
With 3,700 tiles it takes about five minutes; the old wall stays up until the end. Run it as well after a rollback to a version
before v0.1.27 and a new deploy: those versions do not publish which tiles are taken without a picture.

```bash
platform run tiles admin publish --all
```
