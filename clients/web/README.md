# Baldosa web client

TypeScript (strict) + Vite + Lit + a hand-written WebGL2 grid renderer ([ADR-0007](../../docs/adr/0007-native-clients.md)).

```sh
pnpm install
pnpm dev        # http://localhost:5173
pnpm typecheck  # tsc --noEmit
pnpm lint       # eslint + prettier --check
pnpm test       # vitest run
pnpm build      # tsc + vite build → dist/
pnpm gen        # regenerate src/gen/ from ../../contracts (placeholder until M1/M2)
```

Configuration lives in `src/config.ts`; copy `.env.example` to `.env.local` to override
`VITE_API_BASE_URL` and `VITE_CDN_BASE_URL`.

| Directory      | Contents                                              |
| -------------- | ----------------------------------------------------- |
| `src/shell/`   | `<baldosa-app>`: layout, later routing and auth state |
| `src/grid/`    | WebGL2 renderer, shaders, instance layout, view maths |
| `src/bui/`     | BUI renderer (M2)                                     |
| `src/islands/` | Native islands (M2–M4)                                |
| `src/gen/`     | Generated types — do not edit                         |

Profiling: open `/?bench=500` (optionally `&world=256`) and read the `baldosa bench` line in the
console (also `window.__baldosaBench`).
