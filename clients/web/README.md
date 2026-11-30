# Baldosa web client

TypeScript (strict) + Vite + Lit + a hand-written WebGL2 grid renderer ([ADR-0007](../../docs/adr/0007-native-clients.md)).

```sh
pnpm install
pnpm dev        # http://localhost:5173 (needs the API for /v1/config; or open /?fixture=64)
pnpm typecheck  # tsc --noEmit
pnpm lint       # eslint + prettier --check
pnpm test       # vitest run (includes every case of contracts/grid_vectors.json)
pnpm build      # tsc + vite build → dist/
pnpm gen        # regenerate src/gen/ from ../../contracts (gen:check verifies, as CI does)
pnpm bench      # frame times in headless Chrome on a fixture world (--size 256 --frames 600 --dpr 2)
pnpm bench --live  # same, against the seeded world via the running API and MinIO (`just api` + `just seed`)
```

Configuration: the only build-time setting is `VITE_API_BASE_URL` (copy `.env.example` to
`.env.local`). At start-up the client reads `GET {api}/v1/config` and takes the CDN base URL, grid
constants and limits from it. Public data — `world.json`, chunk documents, images — is always read from
`cdn_base_url`, never from the API.

| Directory      | Contents                                                                       |
| -------------- | ------------------------------------------------------------------------------ |
| `src/shell/`   | `<baldosa-app>`: start-up, deep-link routing (`/@x,y`)                         |
| `src/grid/`    | Grid maths (`math.ts`, `lod.ts`, `deeplink.ts`), data (`world-source.ts`,      |
|                | `chunks.ts`, `images.ts`), camera and input, WebGL2 renderer, atlases, fixture |
| `src/bui/`     | BUI renderer (M2)                                                              |
| `src/islands/` | Native islands (M2–M4)                                                         |
| `src/gen/`     | Generated types — do not edit                                                  |

The wall emits a `tile-select` event (`detail`: `{x, y, tile} | null`) on `<baldosa-app>`; the tile
sheet that consumes it arrives in M2.

Development without a server: `/?fixture=N` serves a synthetic N × N world through a fake `fetch`.
Profiling: `/?fixture=256&bench=600` runs a scripted pan-and-zoom and logs `baldosa bench` (also
`window.__baldosaBench`); `pnpm bench` automates this in headless Chrome (`CHROME_PATH` to override).
