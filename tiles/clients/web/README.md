# Baldosa web client

TypeScript (strict) + Vite + a hand-written WebGL2 wall, with everything around it drawn by the shared
`@ehsandar/bui` (React, shadcn/ui; [ADR-0020](../../../docs/adr/0020-shared-bui-react-shadcn-static-web.md)). A static
build served at `/baldosa/`.

```sh
pnpm install    # from the repository root: one workspace for every web package
pnpm dev        # http://127.0.0.1:5173/baldosa/ (needs the API for /v1/config; or open /?fixture=64)
pnpm typecheck  # tsc --noEmit
pnpm lint       # eslint + prettier --check
pnpm test       # vitest run (every case of contracts/grid_vectors.json, the shell, the islands)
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
| `src/shell/`   | `ShellController` (start-up, wall, routing, auth, theme, islands) and its React   |
|                | view (`App.tsx`: dock, `Panel.tsx`); the screen stack (`navigator.ts`), router,   |
|                | tile sheet (`tile-sheet.ts`)                                                      |
| `src/grid/`    | Grid maths (`math.ts`, `lod.ts`, `deeplink.ts`), data (`world-source.ts`,         |
|                | `chunks.ts`, `images.ts`), camera and input, WebGL2 renderer, atlases, fixture    |
| `src/islands/` | Native islands as React components: `SignIn`, `TilePreview`, `ColourPicker`,      |
|                | `ImageUpload` (+ `media/`: decode, crop maths, `CropDialog`, upload jobs), linked |
|                | in a form by `form-link.ts`                                                       |
| `src/api.ts`   | Baldosa's API client (screens, actions, theme, session, data API)                 |
| `src/dev/`     | BUI fixtures and the `/dev/gallery` screens (development builds only)             |
| `src/gen/`     | Generated API and public-document types — do not edit                             |

The wall reports selections to the controller, which opens the tile sheet (public screen from the CDN +
`/tile/{x}/{y}/actions` from the API).

**BUI.** Screens around the wall are server-driven ([SDUI](../../../bui/docs/server-driven-ui.md)) and drawn by
`@ehsandar/bui` (`BuiScreen`, its renderer and shadcn components; its conformance tests run every fixture).
Requests send `Baldosa-UI: 1.1`, `Baldosa-Client: web/<version>` and
`Baldosa-Islands: sign_in,tile_preview,image_upload,colour_picker`, with the session cookie. In development,
`/dev/gallery` shows every fixture (add `?fixture=64` to run without a server).

Development without a server: `/?fixture=N` serves a synthetic N × N world through a fake `fetch`.
Profiling: `/?fixture=256&bench=600` runs a scripted pan-and-zoom and logs `baldosa bench` (also
`window.__baldosaBench`); `pnpm bench` automates this in headless Chrome (`CHROME_PATH` to override).
