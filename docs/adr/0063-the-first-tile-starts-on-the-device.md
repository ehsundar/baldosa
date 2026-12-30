# ADR-0063 · The first tile starts on the device, before anyone signs in

- **Status:** Accepted (the owner's design: people see their picture on the wall before they sign in; the details are this ADR's)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0008](0008-server-driven-ui.md), [ADR-0012](0012-image-pipeline.md), [ADR-0029](0029-content-templates-and-documents.md), [ADR-0042](0042-no-cookies.md)

## Context

A visitor had to sign in before choosing a picture, because only a signed-in person can upload one. The new design turns that around: a free tile, a picture,
its place on the wall, a name, and only then "Who's hanging it?". Showing somebody's picture on the wall is drawing on the grid, which the server's screens (BUI)
cannot do, and signing in loads a new page, which would lose the picture.

## Decision

1. The steps up to signing in are native to the web app (`shell/hang/`): the free tile, framing, the picture in its place, the name, sending. They join the grid,
   sign-in and the image tools as native pieces. The price and everything after it stay the server's screens.
2. Until it is on the wall, the picture is a **draft on the device**: one at a time, in IndexedDB, already cropped (at most 2048 px), with its tile and its name. Nothing is
   sent before somebody signs in, so the server keeps no picture of people it does not know.
3. After signing in the draft is sent by itself, over what exists: the upload, `content.document.create`, `rental.choose_ad`. One key per draft makes a retry harmless.
4. The tile is not reserved. If it is gone, the server offers the nearest free one (`limits.rentals.move_steps`) and charges nothing.
5. The draft is deleted when its tile is lit. Until then the wall offers "Carry on".

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| Uploads by visitors | The draft follows them to another device | Pictures of unknown people to store, limit, moderate and clean up |
| An island inside the server's screen | The steps stay in BUI | The screen would only wrap it: the picture is on the wall, beside the sheet, not in it |
| Reserving the tile for some minutes | No surprise at the end | Anyone could block the wall without an account |

## Consequences

- Easier: people see what they get before they are asked for anything, and a broken connection or a closed tab loses nothing.
- Harder: these texts change with a release of the web app; iOS has to build the same steps.
- A draft stays on the device where it was made, and a browser may delete it after weeks without a visit.
