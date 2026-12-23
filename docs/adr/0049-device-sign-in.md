# ADR-0049 · Devices sign in with a code confirmed on the phone (OAuth device authorisation)

- **Status:** Proposed
- **Date:** 2026-12-23
- **Builds on:** [ADR-0016](0016-platform-identity-service-and-gateway.md), [ADR-0042](0042-web-tokens-in-local-storage.md), [ADR-0047](0047-mosaic-lives-in-this-repository.md)

## Context

mosaic should use the platform's accounts. Native clients sign in with a redirect in the system browser, but the device
has no browser and no keyboard. It has a screen that can show a QR code, and its owner has a phone.

## Decision (proposed)

1. Identity adds the device authorisation grant (RFC 8628):
   - `POST /auth/device` (`client_id=mosaic`) answers a device code, a short user code, `/auth/activate`, the lifetime and
     the polling interval.
   - `/auth/activate` is a page for a signed-in person: it shows the code and which device asks, and they approve or refuse.
   - `POST /auth/token` accepts `grant_type=urn:ietf:params:oauth:grant-type:device_code`, answering
     `authorization_pending`, `slow_down`, `access_denied` or `expired_token` until it is decided.
2. The result is an ordinary `native` session: a 15-minute access token and a rotating refresh token. It appears among the
   person's sessions with the device's name and can be ended there.
3. `mosaic` is one client for the whole device, and its tokens are good in every app, as the web's are.
4. Codes are stored hashed, used once and rate limited, like the others. Caps live in identity's `[limits]`.
5. Tokens stay in the system firmware. Modules never receive them.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Type email and password on the device | Familiar | The platform has no passwords; no keyboard |
| Paste a long-lived key over USB | Trivial to build | Needs a computer; a key that never expires |
| Phone pairs over Bluetooth | No code to compare | Needs a phone app |
| **Device authorisation grant** | A standard; works with the phone's existing sign-in; revocable | New endpoints and a page in identity; phishing risk, so the page must name the device and warn |

## Consequences

- Easier: later devices without a keyboard sign in the same way.
- Harder: polling on the public token endpoint needs rate limits, which identity does not have for sign-in yet.
- Watch out: settings on the device are stored unencrypted, and a module can read all of the device's memory (ADR-0046).
  Before other people's modules run next to a signed-in session, packages need signatures, and the refresh token
  needs encrypted storage.

## Open questions

- Should a device get fewer permissions than its owner, for example no admin actions? Suggested: yes, never `*.admin.*`.
