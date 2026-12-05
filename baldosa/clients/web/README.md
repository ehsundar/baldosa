# Baldosa web client

TypeScript (strict) + Vite + Lit + a hand-written WebGL2 grid renderer ([ADR-0007](../../../docs/adr/0007-native-clients.md)).

```sh
pnpm install
pnpm dev        # http://localhost:5173 (needs the API for /v1/config; or open /?fixture=64)
pnpm typecheck  # tsc --noEmit
pnpm lint       # eslint + prettier --check
pnpm test       # vitest run (every case of contracts/grid_vectors.json, every BUI fixture)
pnpm build      # tsc + vite build → dist/
pnpm gen        # regenerate src/gen/ from ../../contracts (gen:check verifies, as CI does)
pnpm bench      # frame times in headless Chrome on a fixture world (--size 256 --frames 600 --dpr 2)
pnpm bench --live  # same, against the seeded world via the running API and MinIO (`just api` + `just seed`)
```

Configuration: the only build-time setting is `VITE_API_BASE_URL` (copy `.env.example` to
`.env.local`). At start-up the client reads `GET {api}/v1/config` and takes the CDN base URL, grid
constants and limits from it. Public data — `world.json`, chunk documents, images — is always read from
`cdn_base_url`, never from the API.

| Directory      | Contents                                                                          |
| -------------- | --------------------------------------------------------------------------------- |
| `src/shell/`   | `<baldosa-app>`: start-up, routing, screen stack (`navigator.ts`), panel / sheet, |
|                | toasts and confirmations, auth state, tile sheet (`tile-sheet.ts`)                |
| `src/grid/`    | Grid maths (`math.ts`, `lod.ts`, `deeplink.ts`), data (`world-source.ts`,         |
|                | `chunks.ts`, `images.ts`), camera and input, WebGL2 renderer, atlases, fixture    |
| `src/bui/`     | BUI renderer: one Lit element per component (`elements/`), actions and results    |
|                | (`actions.ts`), validation, theme, API client, conformance tests                  |
| `src/islands/` | Native islands: `sign_in`, `tile_preview` (`image_upload`, `colour_picker`: M4)   |
| `src/ui/`      | Component library: shadcn/ui tokens and components for Lit (docs/15)              |
| `src/dev/`     | BUI fixtures and the `/dev/gallery` screens (development builds only)             |
| `src/gen/`     | Generated types — do not edit                                                     |

The wall emits a `tile-select` event (`detail`: `{x, y, tile} | null`) on `<baldosa-app>`; the shell
opens the tile sheet for it (public screen from the CDN + `/tile/{x}/{y}/actions` from the API).

**BUI.** Screens around the wall are server-driven ([SDUI](../../../docs/12-server-driven-ui.md)).
`<bui-screen>` renders a screen document; every component is a light-DOM Lit element styled by the
screen's shadow root, so inputs are real descendants of their `<form>`. Requests send `Baldosa-UI`,
`Baldosa-Client: web/<version>` and `Baldosa-Islands: sign_in,tile_preview`, with the session cookie.
`src/bui/conformance.test.ts` renders every fixture in `bui/contracts/bui-fixtures/` and checks what its
description says. In development, `/dev/gallery` shows every fixture (add `?fixture=64` to run without
a server).

Development without a server: `/?fixture=N` serves a synthetic N × N world through a fake `fetch`.
Profiling: `/?fixture=256&bench=600` runs a scripted pan-and-zoom and logs `baldosa bench` (also
`window.__baldosaBench`); `pnpm bench` automates this in headless Chrome (`CHROME_PATH` to override).
