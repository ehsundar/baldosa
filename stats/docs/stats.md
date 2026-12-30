# Stats

**Summary.** Stats counts what happens in the apps ([ADR-0064](../../docs/adr/0064-stats-count-from-the-bus.md)). The web app sends events in
small batches, the API puts each on the bus under the topic of its type, and stats' own subscriptions add them up, together with what other apps
say on the bus anyway. Admins see "How it's going"; a person sees how often their own tile was opened. It keeps counts, never who did what.

Code name `stats`: crate [`stats/server`](../server), schema and role `stats`, port 8093, the `[stats]` section of the configuration.

```mermaid
flowchart LR
  web[web app<br/>10 events or 10 s] -->|POST /stats/api/v1/events| api[stats API]
  api -->|stats.tiles.*, a topic per type| bus((bus))
  tiles[tiles] -->|tiles.rental.*, tiles.wall.measured| bus
  identity[identity] -->|identity.user.*| bus
  bus --> count[stats' subscriptions] --> db[(schema stats)]
  db --> admin[How it's going]
  db --> own[a person's own tile]
```

## 1. Sending

`Stats` in `@ehsandar/bui` ([`stats.ts`](../../bui/web/src/protocol/stats.ts)) is what a web app uses: `record(type, fields)`, or `recordOnce` for what
counts once in a visit (a browser tab, also across the sign-in page).

- It sends at ten events, or ten seconds after the first one, or when the page is hidden or left. Nothing on the screen waits for it.
- Without a connection it keeps the newest 50 and tries again, less and less often (at most every five minutes). A refusal (4xx, but not 429) is not repeated.
- Every event has an `id` made in the browser, so a batch that is sent twice counts once (the bus's `dedup`).

```http
POST /stats/api/v1/events
{"events": [
  {"id": "…uuid…", "type": "tiles.wall_opened"},
  {"id": "…uuid…", "type": "tiles.tile_opened", "listing_id": "…uuid…"}
]}
→ 202 {"taken": 2}
```

It works signed in or not. An event of an unknown type is left out and the others count, so an old server and a new web app get along. Limits are in
`[limits.events]`: 50 events in a request, 60 requests a minute from one address, or from one person.

## 2. Events

One type, one topic, one count. A new one is a variant of `Event` in [`events.rs`](../server/src/events.rs), the line in the web app that sends it, and a row here.

| Type | Topic | When | Fields |
|---|---|---|---|
| `tiles.wall_opened` | `stats.tiles.wall_opened` | Somebody comes to the wall, once a visit | |
| `tiles.tile_opened` | `stats.tiles.tile_opened` | Somebody opens a tile with something on it, once a visit for each | `listing_id` |
| `tiles.link_followed` | `stats.tiles.link_followed` | …and follows its link, once a visit | `listing_id` |
| `tiles.picture_chosen` | `stats.tiles.picture_chosen` | Somebody chooses a picture for a free tile, once a visit | |

Whoever put a tile up is not somebody opening it: the API leaves those events out while they are signed in
(signed out, it cannot know). Messages carry no person, address or browser. The events of one batch have the same time on the bus, though, so for the 30
days that messages are kept, whoever may see the Bus section can tell that one visit opened these tiles, not whose visit it was.

## 3. Counting

| Subscription | Hears | Keeps |
|---|---|---|
| `stats.events` | `stats.tiles.#` | `daily` (a count per type and UTC day), and `listing_counts` for tiles stats knows |
| `stats.people` | `identity.user.*` | `daily`, `people.new`: first sign-ins |
| `stats.rentals` | `tiles.rental.*` | `rentals`: when a tile went up, until when, and when it came down |
| `stats.wall` | `tiles.wall.measured`, every ten minutes | `wall`: how many tiles there are, and how many people keep lit. Sample tiles are not counted |

The bus runs each message once, in the transaction that counts it, so nothing is counted twice or lost.

The first time stats hears of the wall it asks what is up already (`stats.rentals.wanted`), and Baldosa says it again tile by tile
(`tiles.rental.restated`). Tiles that had come down before that day are not known.

## 4. Screens

- **"How it's going"**, stats' section of the admin site (`/admin/stats`, `stats.admin.view`): who stayed, this week beside the week before, tiles
  going up in 14 days, how full the wall is. *Stayed* counts people whose first 30 days have ended, and of them those who kept a tile up, or put up
  another, after that.
- **`/admin/week`**: the week's first three numbers, for Baldosa's "Today" ([ADR-0072](../../docs/adr/0072-admin-screens-lead-to-other-apps.md)).
- **A person's own tile**: `/stats/tiles/{listing}` inside Baldosa, embedded in the tile's sheet. The gateway sends it to stats
  (`stats_screens` in `platform/caddy/snippets.caddy`). Whoever did not put the tile up gets 404. The numbers are of the picture, so they stay with it when it
  hangs again.

"People opened it" is a visit, not a person: somebody who comes back tomorrow counts again.

## 5. Not there

- Events from mosaic and the other web apps. They need their types in `events.rs` and `stats.<app>.#` as a second subscription.
- Deleting old counts. A day is a few rows; the messages themselves are deleted by the bus after 30 days.
