# Runbook · mosaic goes live (one-off)

**Summary.** Two steps, on purpose: first a release that knows mosaic but does not run it, then the switch. A binary from
before mosaic refuses its configuration, and every app runs in the one process, so doing both at once would leave a
failed release nothing to roll back to. Design: [Pairing](../../../mosaic/docs/pairing.md).

Downtime: the usual seconds of a restart, twice.

## 1. Release, with mosaic off

From the laptop, on a clean `main`. `just release` runs `just ci` first and stops if anything fails.

```bash
git push
```

```bash
just release
```

The website is now at <https://ehsandar.dev/mosaic/>, but it cannot load anything yet. That is expected.

## 2. Give mosaic its database role

It adds a role and a schema. It restarts nothing.

```bash
ssh hetzner /opt/platform/src/platform/postgres/add-app.sh mosaic
```

## 3. Switch it on

In `platform/config/production.toml`, add `"mosaic"` to `[serve] apps` before `"bus"`, and remove the `#` from the three
`[mosaic.…]` sections. Commit, then:

```bash
just deploy-config
```

`deploy.sh config` first checks that it can log in as every app's role, and stops before it changes anything if not (step 2
is missing). Then it makes the secret that mosaic and identity share, restarts `baldosa.service`, waits for every app's
health and checks the sites.

## 4. Check, and pair the first device

```bash
curl -fsS https://ehsandar.dev/mosaic/api/healthz
```

On the device: Settings, Account. It shows its code. If it was used with a local server, set the address first, from
`mosaic/device/`:

```bash
./dev send "platform https://ehsandar.dev"
```

Then open <https://ehsandar.dev/mosaic/>, choose **Add a device**, and enter the six digits on the device.

## If something fails

| When | What to do |
|---|---|
| Step 1 | Nothing: a failed release rolls itself back |
| Step 3 | `git revert HEAD`, then `just deploy-config`. The secret and the database role may stay: this binary accepts them |
| After step 3, back to the release **before mosaic** | First undo step 3, and remove `mosaic.identity.service_secret` and `identity.apps.mosaic.service_secret` from `/etc/baldosa/secrets.toml`: that binary refuses them. Then `just rollback baldosa` |

Afterwards, mark step 2 as live in `mosaic/docs/platform.md` and [STATUS](../../../docs/STATUS.md).
