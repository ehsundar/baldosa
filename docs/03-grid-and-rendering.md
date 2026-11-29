# 03 · Grid & rendering

**Summary.** Tiles are addressed by integer coordinates `(x, y)` with `(0, 0)` as the origin;
`x` grows to the right and `y` grows **downwards** (screen convention). The world is the
rectangle `[min_x, max_x] × [min_y, max_y]`, each edge independently movable by the admin. The
rectangle wraps around like a torus. Data is loaded in 32 × 32 **chunks** whose URLs carry a version
so they can be cached forever. Rendering picks a **level of detail** from the on-screen tile size:
flat accent colours when far away, progressively sharper pictures when close.

---

## 1. Coordinate system

```
            min_x                 0                   max_x
              │                   │                     │
   min_y ─────┼───────────────────┼─────────────────────┼──
              │                   │                     │
              │                   │                     │
       0 ─────┼─────────────── (0,0) ──── x → ──────────┼──
              │                   │                     │
              │                   y                     │
              │                   ↓                     │
   max_y ─────┼───────────────────┼─────────────────────┼──
```

- Tile coordinates are `i32`. Practical bounds will be tiny (hundreds), but `i32` costs nothing.
- A tile `(x, y)` covers the continuous square `[x, x+1) × [y, y+1)` in **world units**.
  Camera positions are `f64` / `float` world units.
- `(0, 0)` always exists — the world can grow but never shrink past the origin.

## 2. World bounds and growth

```
World bounds (inclusive): min_x ≤ x ≤ max_x,  min_y ≤ y ≤ max_y
width  W = max_x − min_x + 1
height H = max_y − min_y + 1
```

The world is a rectangle, not necessarily a square, and **each edge moves independently**:

| Operation | Effect | Example |
|---|---|---|
| Grow east by n | `max_x += n` | `[-8..8] → [-8..12]` |
| Grow west by n | `min_x -= n` | `[-8..8] → [-14..8]` |
| Grow south by n | `max_y += n` | |
| Grow north by n | `min_y -= n` | |

Rules:

1. Growth is **admin-only** and recorded in `world_changes` (who, when, before, after).
2. **Shrinking is not supported** in v1. (It would orphan rentals. If ever needed, it must refuse when
   any active rental lies outside the new bounds.)
3. Growing bumps the world `version` and republishes `world.json`, which clients see on their next fetch of it.
4. Initial world proposal: `[-8..7] × [-8..7]` (16 × 16 = 256 tiles).

## 3. Wrapping (torus topology)

Panning past an edge continues on the opposite edge. Every *world position* maps to exactly one
*canonical tile* inside the bounds:

```
wrap(v, min, size) = min + ((v − min) mod size + size) mod size      // always in [min, min+size)

canonical(x, y) = ( wrap(x, min_x, W), wrap(y, min_y, H) )
```

Consequences:

- The **camera is unbounded**. It may sit at `x = 10 000`; we only canonicalise when looking up a tile.
  To avoid float precision drift over a very long session, the client re-centres the camera by
  whole multiples of `W` / `H` whenever it strays more than one world-width from the origin (invisible to the user).
- The **server always stores canonical coordinates.** Endpoints accept any integer and canonicalise,
  so links like `/@1000,3` still work.
- **Growing the world changes the wrap period.** A camera at `x = 20` showed tile `wrap(20, …)` before
  growth and may show a different tile after. Clients therefore canonicalise their camera into the bounds
  when they receive a new world version.
- **Neighbourhood across the seam is real.** Tile `(max_x, y)` is visually adjacent to `(min_x, y)`.
  Multi-tile listings (v1.x) must be allowed to straddle the seam, or explicitly forbidden — decide then.

### 3.1 Wrapping and the zoom limit

If the world is smaller than the viewport, the same tile would appear several times on screen. We
avoid that with the zoom-out limit (next section), so on screen **each tile appears at most once**.
That keeps hit-testing and "you are here" unambiguous.

## 4. Zoom limits

Let `s` be the on-screen size of one tile in **device-independent pixels** (dp / CSS px).
Viewport size is `Vw × Vh` dp.

```
s_min = max( S_FLOOR, Vw / W, Vh / H )      // can't see more than the whole world on either axis
s_max = min(Vw, Vh) × 0.9                   // one tile nearly fills the screen
```

| Constant | Proposed | Why |
|---|---|---|
| `S_FLOOR` | 4 dp | Even with a big world, never zoom out to sub-pixel tiles (the brief: "I don't want people to zoom out too much"). |
| `s_max` factor | 0.9 | Leaves a margin of neighbouring tiles visible so the user keeps context. |

With a 16 × 16 world on a 400 dp-wide phone, `s_min = 25 dp` — the whole wall fits on screen once.
With a 256 × 256 world on a 1440 px laptop, `s_min ≈ 5.6 px`.

Zoom is applied around the pinch focal point / mouse cursor and clamped to `[s_min, s_max]` with a soft
rubber-band at the limits.

## 5. Chunks

Data is fetched in **chunks of 32 × 32 tiles**.

```
cx = floor(x / 32),  cy = floor(y / 32)          // floor division, works for negatives
chunk (cx, cy) covers x ∈ [32·cx, 32·cx + 31], y ∈ [32·cy, 32·cy + 31]
```

- Chunks are aligned to the **absolute** grid, not to the world bounds, so growing the world never
  re-shuffles existing chunks. Chunks on the border are partially outside the world; those tiles are
  simply absent from the payload.
- Each chunk has a **version** (`bigint`) bumped on any change to a tile inside it (rental start/end,
  listing edit, moderation).
- Clients read everything **from the bucket, not the API** ([Published content](13-published-content.md)):
  - `world.json` holds bounds plus the version of every non-empty chunk. A 256 × 256 world has only
    64 chunks, so this manifest stays tiny. Cached for 10 s.
  - `c/{cx}_{cy}/v{version}.json` is **immutable** for a given version
    (`Cache-Control: public, max-age=31536000, immutable`), so Cloudflare and the client cache it forever.
- Chunk files are generated by the publisher when the chunk changes, never on read.

### 5.1 Chunk payload (draft)

```json
{
  "schema": 1, "cx": 0, "cy": -1, "version": 42,
  "tiles": [
    { "x": 3, "y": -30, "accent": "#3B82F6", "image": "01JD8Q…", "title": "Ehsan's bakery",
      "listing": "01JD8P…", "rev": 5 },
    { "x": 4, "y": -30, "accent": "#F59E0B", "image": "01JD8R…", "title": "Lisbon flat for rent",
      "listing": "01JD8T…", "rev": 2 }
  ]
}
```

Only occupied tiles are listed. Everything else is "empty" and drawn with the background colour.
`listing` + `rev` point at the immutable tile-detail documents in the bucket, so tapping a tile opens its
sheet without touching the API ([Published content §4](13-published-content.md#4-server-driven-ui-on-static-files)).

## 6. Level of detail (LOD)

The renderer chooses what to draw from the **on-screen tile size in physical pixels**
`p = s × devicePixelRatio`:

| LOD | Condition | What is drawn per tile | Image variant |
|---|---|---|---|
| **L0 · Colour** | `p < 24` | Filled square in the accent colour | none |
| **L1 · Thumb** | `24 ≤ p < 96` | Picture | 64 px |
| **L2 · Medium** | `96 ≤ p < 384` | Picture | 256 px |
| **L3 · Large** | `p ≥ 384` | Picture | 1024 px |

```mermaid
stateDiagram-v2
    direction LR
    L0: L0 colour
    L1: L1 thumb 64
    L2: L2 medium 256
    L3: L3 large 1024
    L0 --> L1: p ≥ 24 (+10%)
    L1 --> L0: p < 24 (−10%)
    L1 --> L2: p ≥ 96 (+10%)
    L2 --> L1: p < 96 (−10%)
    L2 --> L3: p ≥ 384 (+10%)
    L3 --> L2: p < 384 (−10%)
```

- **Hysteresis** of ±10 % around each threshold avoids flicker when the user hovers at a boundary.
- **Progressive fallback:** while a higher variant loads, draw the best one already in cache; while
  nothing is cached, draw the accent colour. The colour layer is always drawn underneath, so there is
  never a blank tile.
- **Grid lines** fade in once `p ≥ 12` so the mosaic looks seamless when far and tiled when close.
- **Request budget:** at most N (≈ 6–8) concurrent image requests, prioritised by distance from the
  viewport centre; requests for tiles that left the viewport are cancelled.

### 6.1 What "too far" looks like

At L0 the wall is a pure colour mosaic. A 256 × 256 world at L0 is 65 536 rectangles — trivially cheap
as **one instanced draw call** (WebGL2 / Metal): a per-instance buffer of `(x, y, colour)` per chunk,
re-uploaded only when the chunk version changes.

### 6.2 GPU implementation (same design on WebGL2 and Metal)

Both renderers ([ADR-0007](adr/0007-native-clients.md)) follow one design so they can be reasoned about,
profiled and fixed together:

| Element | Design |
|---|---|
| Geometry | One unit quad; every tile is an **instance**. No per-tile vertex data. |
| Colour layer | Per chunk, an instance buffer of `(local_x, local_y, rgba8)`; drawn with one instanced call per chunk. Rebuilt only on chunk version change. |
| Image layer | Per LOD, **texture atlases** (WebGL2: `TEXTURE_2D_ARRAY`; Metal: `texture2d_array`) with fixed-size slots (64 / 256 / 1024 px). Instance data = `(x, y, layer, slot)`. LRU slot eviction. |
| Uniforms | Camera transform (centre, scale, viewport), world-copy offset, grid-line alpha. |
| Draw order | Background → colour layer → image layer → grid lines → selection highlight. |
| Upload | Images are decoded off the main thread (`createImageBitmap` / ImageIO), then uploaded to their atlas slot. Max N uploads per frame to avoid jank. |
| Frame loop | Render only when dirty (gesture, inertia, new texture, new chunk). Idle = zero GPU work. |
| Precision | Camera in `f64` on the CPU; shaders receive positions relative to the camera, so `f32` precision suffices. |

## 7. Rendering pipeline (per frame)

```mermaid
flowchart LR
    A[camera<br/>cx, cy, s] --> B[visible rect<br/>in world units]
    B --> C[world copies in view<br/>≤ 2×2]
    C --> D[chunks per copy<br/>clipped to bounds]
    D --> E{chunk loaded?}
    E -- no --> F[request chunk<br/>draw background]
    E -- yes --> G[draw colour layer<br/>cached picture per chunk]
    G --> H{LOD ≥ L1?}
    H -- yes --> I[draw images<br/>best cached variant]
    H -- no --> J[done]
    I --> K[grid lines + selection]
    K --> J
```

**Wrapping as world copies.** Rather than canonicalising every tile, the renderer thinks of the plane as
tiled with copies of the world rectangle, copy `(i, j)` shifted by `(i·W, j·H)`. Each frame it:

1. finds which copies intersect the viewport — at most 2 × 2 thanks to the zoom-out limit;
2. for each copy, draws the chunks overlapping the (shifted) visible area, **clipped to the world
   rectangle**, using the same cached per-chunk drawings translated by the copy offset.

Chunks stay aligned to the absolute grid (§5), the seam needs no special case, and no tile is ever drawn twice.

### 7.1 Hit testing

```
world_x = camera.x + (screen_x − Vw/2) / s
world_y = camera.y + (screen_y − Vh/2) / s
tile    = canonical( floor(world_x), floor(world_y) )
```

A tap selects that tile and opens the detail sheet. A drag beyond a few dp is a pan, never a tap.

### 7.2 Memory budget (client)

| Cache | Bound |
|---|---|
| Chunk data | 256 chunks (LRU) |
| Decoded images | ~150 MB of pixels, LRU by last draw time; L3 images evicted first |

## 8. Future optimisations

1. **Chunk atlases.** The server renders, per chunk and LOD, one mosaic image (e.g. 32 × 32 thumbnails of
   64 px = one 2048 × 2048 WebP). Zoomed out views then cost one request per chunk instead of up to 1024.
   Regenerated lazily on chunk version change.
2. **Binary chunk format** if JSON parsing shows up in profiles.
3. **Live updates** via Server-Sent Events carrying `{cx, cy, version}` so open clients refresh changed chunks.

## 9. Open questions

- Is `y` growing downwards acceptable for user-facing coordinates (e.g. in share links)? Alternative: show
  maths-style coordinates (y up) in the UI while storing screen-style. Default: y down everywhere, simplest.
- Initial world size: 16 × 16?
- Should the very first view at `(0, 0)` show the whole world (zoomed out) or a comfortable mid zoom? Default: mid zoom (L1/L2).
