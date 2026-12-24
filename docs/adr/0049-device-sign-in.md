# ADR-0049 · Devices are paired from both sides, belong to one person, and get their tokens through mosaic

- **Status:** Accepted (the owner's choice of pairing); its last consequence is changed by [ADR-0059](0059-devices-in-other-apps.md)
- **Date:** 2026-12-24
- **Builds on:** [ADR-0016](0016-platform-identity-service-and-gateway.md), [ADR-0033](0033-one-binary.md), [ADR-0042](0042-web-tokens-in-local-storage.md), [ADR-0047](0047-mosaic-lives-in-this-repository.md)

## Context

mosaic should use the platform's accounts, but it has no browser and no keyboard. The owner wants pairing from the
website, proven from both sides, with every device registered once and paired with one person at a time.

## Decision

1. mosaic gets a server app, `mosaic/server` (crate, schema and app id `mosaic`), and a website at `/mosaic/`. It owns
   devices and pairing ([Pairing](../../mosaic/docs/pairing.md)).
2. **A device has an identity of its own:** the hardware id burnt into its chip, and a random 256-bit secret it makes on
   its first start. The server keeps the secret's hash and gives the device a short, permanent **device code**. The
   hardware id is unique, so hardware is registered once.
3. **Pairing needs both sides.** The person types the device code on the website; the website shows six digits; the
   person enters them on the device. The digits last ten minutes and five tries.
4. **One owner at a time.** The owner is a column of the device's row. A paired device can be added by nobody, not even
   after its memory was erased, until its owner removes it on the website or the device itself lets go.
5. **Identity stays the only issuer of sessions.** An app with `device_sessions` may open a native session of its own
   for a person, ask for access tokens by session id, and end it. The device never holds a refresh token: it asks
   mosaic for an access token with its secret. When the session ends (sign out everywhere, suspension), so does the
   pairing.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| OAuth device authorisation (RFC 8628), confirmed on the phone | A standard; no digits to enter | One direction only; says nothing about owning the device. First proposed here, and declined |
| Sign in on the Mac and pass the session over USB | Little to build | Needs a cable and a computer |
| The phone signs in through a page on the device | Nothing to type | No HTTPS on the device; both must share a network |
| Pairing inside identity | One service fewer | Identity would learn about hardware; it should only know people and sessions |
| Refresh tokens on the device | As other native apps | Rotation can lock out a device that loses an answer; one more secret in unencrypted memory |
| A key pair instead of a secret | The secret never leaves the device | More code on the chip; HTTPS and a stored hash suffice at this scale |

## Consequences

- Easier: removing a device works at once, and other device-like things can use the same three calls of identity.
- Harder: a device whose owner cannot be reached and whose memory was erased stays locked. An admin action for
  that is not built.
- Watch out: `mosaic` can open a session for any active person, so its service secret is as sensitive as identity's.
- Watch out: the device's memory is not encrypted, and modules can read it ([ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md)).
  Signed packages come before other people's modules.
- For now a device's token is good for mosaic's own API only. Opening other apps to it, without admin permissions, comes
  with the first platform app on the device.
