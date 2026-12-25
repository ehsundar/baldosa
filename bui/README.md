# BUI

BUI is the server-driven UI shared by every app on `baldosa.app` ([ADR-0020](../docs/adr/0020-shared-bui-react-shadcn-static-web.md)).
An app describes its screens on the server; BUI carries them and draws them. What an app adds is only what is its
own: its screens and actions, and the odd native island.

| Path | What it is |
|---|---|
| `rust/` | Crate `bui`: protocol types, builders, validation, capability negotiation, JSON Schema, fixtures |
| `server/` | Crate `bui-server`: serving BUI from axum: capability headers, ETags, document checks, idempotent actions over an app's own `Store`, permissions, and the admin kit (`admin`: an app's section of the admin site) |
| `contracts/` | Generated and committed: `bui.schema.json` and `bui-fixtures/` (the conformance fixtures); `editor-markdown.json`, written by hand (the editor's conversion) |
| `web/` | Package `@ehsandar/bui`: shadcn/ui components, the BUI renderer, the app shell (with mounts) and the admin site (`createAdminApp`) (React, Tailwind v4) |

The protocol is specified in [bui/docs/server-driven-ui.md](docs/server-driven-ui.md) and the look in
[bui/docs/design-system.md](docs/design-system.md). The rich-text editor is in [bui/docs/editor.md](docs/editor.md).

## Using it in an app

Server (Rust): `bui = { path = "../../bui/rust" }` and `bui-server = { path = "../../bui/server" }`. Build
screens with `bui::build::*` and answer `GET /v1/ui/screens{route}`, `POST /v1/ui/actions/{id}` and
`GET /v1/ui/theme` with `bui_server::http` (headers, ETags), `bui_server::documents` (checks) and
`bui_server::idempotency::run_once` (implement its `Store` with the app's SQL; Tasks' `ui.rs` is a
compact example).

Web: a Vite app with `"@ehsandar/bui": "workspace:*"`, a stylesheet and one call:

```css
/* src/main.css */
@import '@ehsandar/bui/styles.css';
```

```ts
// src/main.ts
import { createApp } from '@ehsandar/bui';
import './main.css';

createApp({
  appId: 'todos',
  name: 'Tasks',
  basePath: import.meta.env.BASE_URL,
  apiBaseUrl: '/todos/api',
  version: '0.1.0',
  nav: [{ label: 'Inbox', route: '/todos', icon: 'check' }],
  // Optional: the bell for messaging's inbox (messaging/docs/messaging.md §8), hidden where it is not mounted.
  inbox: true,
});
```

`vite build` gives static files; Caddy serves them. No server rendering, ever (ADR-0020).

## Changing BUI

- **A component or action:** add it to the crate (types, builder, validation, a fixture), run `just gen`, render it in
  `web/src/render/`, and check it in the gallery (`just gallery`). Every renderer must pass the fixtures.
- **A shadcn component:** `pnpm -C bui/web ui:add <name>`; it rewrites the CLI's imports to relative ones.
- **Something only one app needs:** keep it in that app (an island, an app action). It moves into BUI when a second
  app needs it.
