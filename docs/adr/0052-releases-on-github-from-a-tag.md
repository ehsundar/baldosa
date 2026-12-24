# ADR-0052 · Releases run on GitHub Actions, from a tag

- **Status:** Accepted (the owner's choice)
- **Date:** 2026-12-24
- **Replaces:** the decision of 2026-12-19 to release from the laptop ([decision log](../decision-log.md))
- **Amends:** [ADR-0051](0051-mosaic-firmware-updates.md) §2 and §4

## Context

Production was released from the laptop because Actions minutes cost money and the releases there kept failing. The
repository is public now, and jobs start again. With mosaic's firmware ([ADR-0051](0051-mosaic-firmware-updates.md)) a release also needs
ESP-IDF and a signing key, which ties it even more to one machine. The owner wants a release to be a tag on GitHub.

While `deploy.yml` was not used it fell behind: mosaic's website was missing, and its list of steps was a copy of the one in `release.sh`.

## Decision

1. **Pushing a `v*` tag releases that commit:** all checks, the binary, the web apps and, if it has changed, the firmware; then
   the deploy. Nothing is deployed unless everything is green. Pushes to branches still run nothing.
2. **One script deploys,** `platform/ship.sh`, from GitHub and from the laptop. `just release` stays for when GitHub does not work.
3. **The firmware is built there too,** in Espressif's image of the ESP-IDF version we use. The message of the tag is what is new.
4. **The signing key is also a GitHub secret,** `MOSAIC_FIRMWARE_KEY` in the `production` environment. Only the firmware job gets it. The
   build compares it with the fingerprint in `mosaic/device/signing-key.sha256`, so a wrong key fails there and not on devices.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Release from the laptop, then tag | The key stays in one place; nothing to set up | One machine with every toolchain |
| Build the firmware on the laptop, the rest on GitHub | The key stays off GitHub | Two steps that have to match, one of them easy to forget |
| A runner of our own on the VM | No limits of GitHub's | 2 vCPUs shared with production; a public repository must not have one |

## Consequences

- Easier: a release needs only Git, from any machine, and leaves a record.
- Harder: whoever controls the GitHub account can sign firmware and deploy. It needs two-factor sign-in, and actions of
  others should be few.
- Watch out: a secret cannot be read back from GitHub. It is not the backup of the key.
- Watch out: a failed payment stopped all jobs once, on 2026-12-18. `just release` is the way around that.
- Follow-up: allow only `v*` tags to use the `production` environment.
