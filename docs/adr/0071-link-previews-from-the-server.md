# ADR-0071 · A link to a tile shows its picture in messages

- **Status:** Accepted (decided while building the owner's design; the owner is told afterwards)
- **Date:** 2026-12-30
- **Builds on:** [ADR-0007](0007-native-clients.md), [ADR-0011](0011-bucket-first-public-reads.md)

## Context

People share their tile in chats. The programs that draw a preview run no scripts, and our pages are static: every link looked the same, without a picture.

## Decision

1. The gateway knows those programs by their **User-Agent**, on `/tiles/@x,y` only, and asks Baldosa for `GET /v1/preview/@x,y`: a page that is only a head, with the picture's title
   and the picture from the public bucket. Everybody else gets the app as before.
2. It says what the wall shows and nothing more. A tile with nothing on it, or a hidden picture, gets the wall's own preview.
3. The preview shows the tile's own **square picture**. Composing a wide card with the wall around it is left out.
4. This is **not server rendering** ([ADR-0007](0007-native-clients.md) stands): nobody sees this page, and it has no body to speak of.

## Alternatives considered

| Option | Pros | Cons |
|---|---|---|
| A static page for each tile in the bucket | Works for any program | A file more for each publish, and the web app would have to start from it |
| Render every page on the server | One way for all | Against ADR-0007, for a few lines of head |
| One preview for the whole wall | Nothing to build | The reason to share a tile is the picture on it |

## Consequences

- Easier: what a shared link looks like is decided in one place.
- Harder: a program that is not on the list shows the wall's preview until it is added to the snippet.
