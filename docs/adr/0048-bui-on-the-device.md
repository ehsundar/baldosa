# ADR-0048 · mosaic renders BUI natively, as a BUI 1.0 client in the system firmware

- **Status:** Accepted
- **Date:** 2026-12-23
- **Builds on:** [ADR-0008](0008-own-sdui-protocol.md), [ADR-0020](0020-shared-bui-react-shadcn-static-web.md), [ADR-0045](0045-mosaic-shared-ui-kit-and-system-library.md)

## Context

Platform apps describe their screens in BUI, and each client draws them with its own controls. The device has 8 MB of
RAM, draws in software on a 2-inch screen, and has touch but no keyboard. Its apps so far are native modules
([ADR-0046](0046-mosaic-apps-as-modules-in-a-system-firmware.md)).

## Decision

1. A component `mosaic/device/components/bui` turns a BUI document into a page made of the UI kit (`ui_*`). It
   parses JSON and draws; it does no networking and knows no app. Whoever opens a page receives its actions.
2. The device declares `Baldosa-UI: 1.0`, `Baldosa-Client: mosaic/<version>` and no islands. 1.0 is the frozen core,
   and `Screen::for_client` already rewrites anything newer. It moves to 1.1 when checkbox rows are drawn.
3. The renderer, networking and tokens belong to the system firmware, not to app modules.
4. A platform app needs no module: the system shows its BUI screens. Modules stay for what must work offline or
   be drawn by hand, such as Pomodoro.
5. The device is held to the shared fixtures (`bui/contracts/bui-fixtures/`): every 1.0 document opens, and unknown
   things degrade as BUI §9 says.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A browser or web view | No renderer to write | None runs on this chip |
| Render on the server and send pictures | Tiny client | Every touch waits for the network; blurry; a server renderer to run |
| A device-only protocol | Could fit the small screen exactly | A second protocol for every app, which BUI exists to avoid |
| Generated C types from the schema | Typed | Much code for a tolerant reader; unknown fields must be ignored anyway |
| **A small tolerant renderer in C on the UI kit** | Every platform app appears on the device; looks native there | A third renderer to keep in step |

## Consequences

- Easier: a new platform app reaches the device without a firmware update.
- Harder: screens built for wide windows are long on 480 pixels. Fix that in the renderer first, not per app.
- Known gaps: no text input (values are shown and submitted unchanged), no pictures (the public bucket has WebP,
  which the device does not decode yet), Western European characters only.
