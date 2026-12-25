<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/baldosa-logo/logo/logo-on-dark.svg">
    <img src="docs/baldosa-logo/logo/logo-on-light.svg" alt="Baldosa" height="72">
  </picture>
</p>

<h3 align="center">A home for small apps: one sign-in, on the web and on a little touchscreen on your desk.</h3>

<p align="center">
  <a href="https://baldosa.app/tiles/"><b>Explore the wall</b></a> ·
  <a href="https://baldosa.app/todos/">Plan your day</a> ·
  <a href="#mosaic-the-platform-on-your-desk">Meet the device</a> ·
  <a href="#run-it-yourself">Run it yourself</a>
</p>

<p align="center">
  <a href="https://baldosa.app/tiles/"><img src="docs/images/zoom.webp" alt="Zooming into the wall: from far away its tiles form a sunset, up close each one is a little poster" width="960"></a>
</p>

It started with one idea: a wall of square tiles that everybody shares. From far away it is a mosaic; up close, every
tile is somebody's little poster. *Baldosa* is Spanish for a floor tile. Around the wall grew a task manager, a blog, a
store and a device, which all share one account and one design.

## Baldosa, the wall

**Pick a free tile, put up a picture, and it is yours until it resets.** Your bakery, your band, your lost cat. Drag to
wander, zoom to look closer, tap to read. The wall has no end: past one edge comes the other. Looking around needs no account.

<img src="docs/images/tile.webp" alt="The wall with one tile open: Saturday sourdough, its picture, a description and its owner" width="100%">

<table>
  <tr>
    <td align="center" width="33%"><img src="docs/images/phone-wall.webp" alt="The wall on a phone" width="250"></td>
    <td align="center" width="33%"><img src="docs/images/phone-tile.webp" alt="A tile open on a phone" width="250"></td>
    <td align="center" width="33%"><img src="docs/images/phone-free-tile.webp" alt="A free tile on a phone, with a button to buy it" width="250"></td>
  </tr>
  <tr>
    <td align="center"><b>Wander</b> around</td>
    <td align="center"><b>Tap</b> what catches your eye</td>
    <td align="center"><b>Claim</b> a free one with coins</td>
  </tr>
</table>

**[Open the wall →](https://baldosa.app/tiles/)**

## Tasks, a calm to-do list

**Type a whole task in one line.** `Call Ana #Home p1 @fri` goes to the project Home, with priority 1, on Friday. There are
projects, labels, sub-tasks and a page for today, and nothing that nags.

<table>
  <tr>
    <td width="72%"><img src="docs/images/tasks.webp" alt="Today's tasks in a browser" width="100%"></td>
    <td width="28%" align="center"><img src="docs/images/phone-tasks.webp" alt="Today's tasks on a phone" width="220"></td>
  </tr>
</table>

**[Open Tasks →](https://baldosa.app/todos/)**

## mosaic, the platform on your desk

**The same apps on a small box with a touchscreen.** mosaic is our own operating system for a
[2.16-inch ESP32-S3 board](https://docs.waveshare.com/ESP32-S3-Touch-AMOLED-2.16), with an app store. Pair it with your account and today's
tasks are next to your keyboard. Turn the box to start a focus timer, or tilt it to dodge asteroids.

<table>
  <tr>
    <td align="center" width="33%"><img src="docs/images/mosaic-home.webp" alt="The home screen of mosaic with its apps" width="250"></td>
    <td align="center" width="33%"><img src="docs/images/mosaic-wall.webp" alt="The whole wall on mosaic, its tiles forming a sunset" width="250"></td>
    <td align="center" width="33%"><img src="docs/images/mosaic-tiles.webp" alt="Tiles of the wall on mosaic, closer" width="250"></td>
  </tr>
  <tr>
    <td align="center"><b>Home</b></td>
    <td align="center"><b>Baldosa</b>, the whole wall</td>
    <td align="center"><b>Baldosa</b>, closer</td>
  </tr>
  <tr>
    <td align="center"><img src="docs/images/mosaic-tasks.webp" alt="Today's tasks on mosaic" width="250"></td>
    <td align="center"><img src="docs/images/mosaic-pomodoro.webp" alt="A focus timer of 25 minutes on mosaic" width="250"></td>
    <td align="center"><img src="docs/images/mosaic-battleship.webp" alt="A spaceship among asteroids on mosaic" width="250"></td>
  </tr>
  <tr>
    <td align="center"><b>Tasks</b> for today</td>
    <td align="center"><b>Pomodoro</b>: turn to start</td>
    <td align="center"><b>Battleship</b>: tilt to steer</td>
  </tr>
</table>

**[Get to know mosaic →](mosaic/README.md)** · [Write an app for it](mosaic/docs/sdk.md)

<sub>The screenshots are of the real apps and the real device, with sample tiles and tasks. The wall on mosaic is built, but not released yet.</sub>

## What makes it interesting to build on

- **A new app starts with the boring parts done.** Sign-in, permissions, content, payments, messages and an admin section
  come from the platform.
- **Screens are data.** The server describes a screen once; React draws it on the web and C draws it on the device. New screens need
  no release of the client. We call it [BUI](bui/docs/server-driven-ui.md).
- **One of everything.** One Rust binary, one PostgreSQL, one small server. No containers for our own code, no server
  rendering, no ORM, and [zero cookies](docs/adr/0042-web-tokens-in-local-storage.md).
- **Apps stay apart.** Each has its own database schema and hears from the others through events on a
  [shared bus](bus/docs/bus.md), so one can be added or dropped without touching the rest.

```mermaid
flowchart LR
    web[Web apps<br/>React] --> gw[One gateway<br/>Caddy]
    box[mosaic<br/>C on an ESP32-S3] --> gw
    gw --> apps
    subgraph apps [One Rust binary]
        direction TB
        a[tiles · todos · cms · store · mosaic]
        b[identity · messaging · bus]
    end
    apps --> pg[(PostgreSQL<br/>a schema per app)]
    apps --> r2[(Public bucket<br/>pictures and pages of the wall)]
```

## Run it yourself

You need Docker, Rust, Node with pnpm, and [`just`](https://just.systems); [local development](docs/runbooks/local-development.md) has the details.

```bash
just setup   # install, start Postgres + MinIO + gateway, migrate, seed the CMS
```

```bash
just seed    # fill the wall with sample tiles
```

```bash
just dev     # run every app
```

Then open <http://localhost:8000/tiles/>. Signing in takes any email address and no password. `just check` and `just test` run the checks.

## Find your way around

| Folder | What it is | Start with |
|---|---|---|
| `tiles/` | Baldosa, the wall: hand-written WebGL2 on the web | [Product](tiles/docs/product.md) |
| `todos/` | Tasks | [Tasks](todos/docs/todos.md) |
| `mosaic/` | The device: its system, apps, server and website | [mosaic](mosaic/README.md) |
| `cms/` | Pages, the blog, and content inside other apps | [CMS](cms/docs/cms.md) |
| `store/` | Products, invoices and the coin wallet. Live, with payments in money off until Stripe is set up | [Store](store/docs/store.md) |
| `identity/` | Sign-in, roles and permissions | [Identity](identity/docs/identity.md) |
| `messaging/` | Messages to people: inbox, email and devices | [Messaging](messaging/docs/messaging.md) |
| `admin/` | One admin site, with a section from each app | [Admin](admin/docs/admin.md) |
| `bui/` | The shared server-driven UI and design system | [Server-driven UI](bui/docs/server-driven-ui.md) |
| `bus/`, `media/` | Events, retries and schedules in Postgres; pictures | [Bus](bus/docs/bus.md), [Media](media/docs/media-pipeline.md) |
| `cli/`, `kit/` | The one binary, and the template of every app | [App template](kit/docs/app-template.md) |
| `platform/`, `landing/` | The server's configuration and releases; the front page | [Infrastructure](platform/docs/infrastructure.md) |

The [documentation index](docs/README.md) lists everything, the [ADRs](docs/adr/) say why it is built this way, and
[STATUS](docs/STATUS.md) says what is built and deployed, and the [board](docs/board.md) what is next.

## Licence

A private hobby project whose code is public. The licence is to be decided, except for `mosaic/`, which is [GPL-3.0](mosaic/LICENSE).
