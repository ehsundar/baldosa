# Runbook · mosaic's app store goes live (one-off)

**Done on 2026-12-24.** Kept for the rollback at the end. Two steps, for the same reason as [last time](mosaic.md): a binary from before the store refuses its
configuration, so the release comes first. Design: [Apps](../../../mosaic/docs/apps.md).

Devices with the older firmware keep working throughout: they ignore what they do not know.

## 1. Release

From the laptop, on a clean `main`:

```bash
git push
```

```bash
just release
```

mosaic now has its tables and events, and logs `mosaic.storage has no keys: no apps are published`. The store is empty.

## 2. Give it the bucket

In `platform/config/production.toml`, remove the `#` from `[mosaic.public]` and its two lines. Commit, then:

```bash
just deploy-config
```

`deploy.sh config` copies the bucket's keys from `tiles.storage.*` to `mosaic.storage.*` and restarts `baldosa.service`. mosaic publishes its
apps when it starts:

```bash
curl -fsSI https://baldosa-cdn.ehsandar.dev/mosaic/apps/timer/app.json
```

It must answer `200` with an `ETag`. Asking again with that value in `If-None-Match` must answer `304`; without that, devices
download every app at every start.

## 3. The device

From `mosaic/device/`. Installed modules, settings and the pairing stay.

```bash
./dev run os
```

Open the store on the device, get Timer, and see it on <https://ehsandar.dev/mosaic/> under the device.

## If something fails

| When | What to do |
|---|---|
| Step 1 | Nothing: a failed release rolls itself back |
| Step 2 | `git revert HEAD`, then `just deploy-config`. The keys may stay: this binary accepts them |
| Back to the release before the store | First undo step 2 and remove the `mosaic.storage.*` lines from `/etc/baldosa/secrets.toml`, which that binary refuses. Then `just rollback baldosa`. The new tables may stay |
