# ADR-0047 · mosaic, the device, lives in this repository as a client of the platform

- **Status:** Accepted (2026-12-23, the owner's decision)
- **Date:** 2026-12-23
- **Builds on:** [ADR-0019](0019-native-processes-one-caddy-monorepo.md), [ADR-0038](0038-code-names-apart-from-product-labels.md)

## Context

mosaic began on 2026-12-23 as a playground in a repository of its own: a small operating system with an app store for
one ESP32-S3 box with a 480 × 480 touchscreen. The owner likes the result and wants it to be part of the platform:
showing the platform's screens and signing in with the platform's accounts. BUI's contracts and fixtures, and the
identity service, are here.

## Decision

1. mosaic moves here, history included, under the code name `mosaic`. The ADRs worth keeping became
   [ADR-0045](0045-mosaic-shared-ui-kit-and-system-library.md) and
   [ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md); its ADR-0001 (record decisions) repeated ours.
2. The firmware is `mosaic/device/`, a client like `tiles/clients/ios`; its documents are `mosaic/docs/`. If mosaic
   needs a server app, it is `mosaic/server/` on the app template ([ADR-0033](0033-one-binary.md)).
3. The firmware keeps its own toolchain (ESP-IDF, CMake, `./dev`). It is no member of the Cargo or pnpm
   workspaces, and `just check`, `just test` and releases do not build it.
4. `mosaic/` stays under the GPL-3.0 (`mosaic/LICENSE`), as published; the rest of the repository has no licence yet.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Stay in its own repository | Small, independent, its own licence | BUI fixtures and schema would be copied and drift; one change needs two commits |
| A Git submodule | Separate history | Two-step commits for every change, easy to leave out of step |
| **Move here with history** | One commit can change protocol, server and device; one set of docs and ADRs | 10 MB of factory firmware and fonts join the repository; a second, unrelated toolchain |

## Consequences

- Easier: the device is tested against the same BUI fixtures as the web, in the same commit as a protocol change.
- Harder: `just ci` does not catch a broken firmware build; whoever changes the device or BUI's core runs
  `./dev build os` and `./dev fixtures`.
- Watch out: the repository is public. The board dump, Wi-Fi networks and local app store are ignored by
  `mosaic/device/.gitignore`.
- The old repository `ehsundar/mosaic` is no longer worked on.
