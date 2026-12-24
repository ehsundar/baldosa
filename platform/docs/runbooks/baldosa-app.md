# Runbook · Moving to `baldosa.app` (one-off)

**Released on 2026-12-24.** Step 5 is still to do.

**Summary.** The platform leaves `ehsandar.dev` for `baldosa.app`. Everything new is prepared first, then one release switches over.
There are no redirects, and everyone signs in again. `ehsandar.dev` stays the owner's: its mail records and `vpn.ehsandar.dev` are not touched,
and its website is a project of its own.

Steps 1 to 3 are for a person: they need the owner's logins. While they are done the old site keeps working, except that the wall at
`ehsandar.dev/tiles/` cannot read the bucket from step 1 until the release.

## 1. Cloudflare

1. The zone id of `baldosa.app` is in `zone.id` of [`platform/r2/buckets.json`](../../r2/buckets.json). It is not a secret. After looking at the
   dry run:

   ```bash
   just r2-apply --dry-run
   ```

   ```bash
   just r2-apply
   ```

   This attaches `cdn.baldosa.app` and moves the CORS rules to `https://baldosa.app`. `baldosa-cdn.ehsandar.dev` stays attached until step 5.
2. Add the cache rule for `cdn.baldosa.app`, as in [server setup §1](server-setup.md#1-cloudflare-human). Copy whatever else is set on the old zone
   (always use HTTPS, WAF rules).
3. Point the new names at the tunnel. Log in for the zone `baldosa.app` first. The login file holds one zone, and
   `cloudflared` does not replace it, so the old one makes room (it is needed again for records in `ehsandar.dev`).

   ```bash
   mv ~/.cloudflared/cert.pem ~/.cloudflared/cert-ehsandar.dev.pem
   ```

   ```bash
   cloudflared tunnel login
   ```

   ```bash
   cloudflared tunnel route dns -f hetzner baldosa.app
   ```

   ```bash
   cloudflared tunnel route dns -f hetzner www.baldosa.app
   ```

   Check in the dashboard that both records are in the zone `baldosa.app`. Until the release they answer 404.
4. To receive mail at `hello@baldosa.app`, set up Email Routing. Without it, answers to the platform's emails are lost.

## 2. Google

Google Cloud → Credentials → the web client: **add** `https://baldosa.app/auth/google/callback`. Keep the old address until step 5. Add
`baldosa.app` to the authorised domains of the consent screen.

## 3. Stripe and Resend

- **Resend:** add the domain `baldosa.app` and its DNS records ([platform runbook §7](platform.md)), and wait until it is verified. Check that the API
  key may send from it. Change the webhook to `https://baldosa.app/messaging/hooks/resend`.
- **Stripe:** change the webhook to `https://baldosa.app/store/api/webhooks/stripe`.

Changing an endpoint's address keeps its signing secret. A new endpoint has a new one, which goes into `/etc/baldosa/secrets.toml`.

## 4. Release

Release as always ([Deploy](deploy.md)). It installs the gateway, the tunnel's hostnames and the configuration, and checks `https://baldosa.app`
at the end. If the variable `PLATFORM_URL` is set on GitHub, it has to be the new address.

Then rewrite the texts that were seeded with the old name. **This replaces what editors changed in the seeded pages and in the wording of messages.**

```bash
ssh hetzner platform run cms seed --overwrite
```

Check:

- Sign in at <https://baldosa.app/tiles/>. The wall and its pictures load from `cdn.baldosa.app`.
- <https://baldosa.app/admin/>, <https://baldosa.app/todos/>, <https://baldosa.app/store/> and <https://baldosa.app/c/> open.
- An invitation from the admin site arrives from `hello@baldosa.app`.

The mosaic box remembers its server. Over USB, from `mosaic/device/` (it stays paired). It needs TLS 1.2, so the zone's minimum TLS version must not
be higher:

```bash
./dev send "platform https://baldosa.app"
```

## 5. Tidy up, a few days later

- Once `https://cdn.baldosa.app/mosaic/firmware/latest.json` names an image on `cdn.baldosa.app` (it does after the next firmware release), detach
  `baldosa-cdn.ehsandar.dev` from the bucket.
- Remove Google's old redirect address and the old domain in Resend.
- `ehsandar.dev` and `www.ehsandar.dev` still point at the tunnel, which answers 404. Point them at the blog when it is there. Leave the `MX`, `TXT` and `vpn`
  records alone.

## Going back

Before step 5, release the commit from before the move, with its `buckets.json` applied again. The old records, the old CDN address and Google's old redirect are
still there. Stripe's and Resend's webhooks have to be changed back.
