# Grid & rendering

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
5. "North" is `min_y` and "west" is `min_x` (y grows downwards). Growing by `n` requires
   `1 ≤ n ≤ limits.world.grow_per_edge_max` and a result with `W ≤ max_width`, `H ≤ max_height`
   ([Limits §5](limits.md#5-world-and-grid)); bounds always contain `(0, 0)`.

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
  whole multiples of `W` / `H` whenever it strays more than one world size from the origin
  (`|x| > W` or `|y| > H`), invisible to the user:
  `x' = x − floor((x − min_x) / W) × W` (likewise `y`), which lands in `[min_x, max_x + 1]`.
- The **server always stores canonical coordinates.** Endpoints accept any integer and canonicalise,
  so links like `/@1000,3` still work.
- **Growing the world changes the wrap period.** A camera at `x = 20` showed tile `wrap(20, …)` before
  growth and may show a different tile after. Clients therefore canonicalise their camera into the bounds
  (same formula) when they receive a new world version.
- **Neighbourhood across the seam is real.** Tile `(max_x, y)` is visually adjacent to `(min_x, y)`.
  Multi-tile listings (v1.x) must be allowed to straddle the seam, or explicitly forbidden — decide then.

### 3.1 Wrapping and the zoom limit

If the world is smaller than the viewport, the same tile would appear several times on screen. We
avoid that with the zoom-out limit (next section), so on screen **each tile appears at most once**.
That keeps hit-testing and "you are here" unambiguous. (Exactly at the limit with a fractional camera
position, one column or row can be partly visible at both edges, one world size apart; a screen point
still maps to exactly one tile.)

## 4. Zoom limits

Let `s` be the on-screen size of one tile in **device-independent pixels** (dp / CSS px).
Viewport size is `Vw × Vh` dp.

```
s_min = max( max(S_FLOOR, Vw / W), Vh / H )   // can't see more than the whole world on either axis
s_max = (min(Vw, Vh) × P) / 100               // one tile nearly fills the screen (P = 90)
if s_max < s_min: s_max = s_min               // tiny worlds: "at most one world" wins
```

| Constant | Proposed | `/v1/config` → `grid` | Why |
|---|---|---|---|
| `S_FLOOR` | 4 dp | `zoom_out_floor_dp` | Even with a big world, never zoom out to sub-pixel tiles (the brief: "I don't want people to zoom out too much"). |
| `P` | 90 % | `zoom_in_max_viewport_percent` | Leaves a margin of neighbouring tiles visible so the user keeps context. |

The last rule only matters for very small worlds: in a 1-wide world `Vw / W = Vw` exceeds 90 % of the
viewport, so the zoom range collapses to the one scale that shows exactly one world.

With a 16 × 16 world on a 400 dp-wide phone, `s_min = 25 dp` — the whole wall fits on screen once.
With a 256 × 256 world on a 1440 px laptop, `s_min ≈ 5.6 px`.

Zoom is applied around the pinch focal point / mouse cursor and clamped to `[s_min, s_max]` with a soft
rubber-band at the limits: a gesture may stretch its raw scale at most 2× past a limit (shown about
27 % past it), then springs back when it ends.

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
- Clients read everything **from the bucket, not the API** ([Published content](published-content.md)):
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

Only occupied tiles are listed, and in `taken` those that show nothing but are not free: these are drawn as plain
squares (`TAKEN_TILE_COLOUR`), so that they do not look free. Everything else is free, and drawn as an unlit
tile (`EMPTY_TILE_COLOUR`).
`listing` + `rev` point at the immutable tile-detail documents in the bucket, so tapping a tile opens its
sheet without touching the API ([Published content §4](published-content.md#4-server-driven-ui-on-static-files)).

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
  Thresholds `t_i` and the percentage `h` come from `/v1/config` (`grid.lod_thresholds_px`,
  `grid.lod_hysteresis_percent`). Exactly:
  - `up_px[i] = (t_i × (100 + h)) / 100` and `down_px[i] = (t_i × (100 − h)) / 100`: integer product,
    then one double division (L0 → L1 at `p ≥ 26.4`, L1 → L0 at `p < 21.6`, and so on).
  - First frame (no current level): the number of `t_i` with `p ≥ t_i` (plain thresholds).
  - Afterwards, from the current level: step up while `p ≥ up_px[level]`, then step down while
    `p < down_px[level − 1]`. A fast zoom may change several levels in one frame.
- **Progressive fallback:** while a higher variant loads, draw the best one already in cache; while
  nothing is cached, draw the accent colour. The colour layer is always drawn underneath, so there is
  never a blank tile.
- **Gaps** between the tiles show the night behind them: they grow with the tiles, and there are none far out, so the
  mosaic looks seamless when far and tiled when close (`tileGapPx`). Pictures fade into the colour below them
  as the tiles get small (`pictureAlpha`).
- **Request budget:** at most N (≈ 6–8) concurrent image requests, prioritised by distance from the
  viewport centre; requests for tiles that left the viewport are cancelled.

### 6.1 What "too far" looks like

At L0 the wall is a pure colour mosaic. A 256 × 256 world at L0 is 65 536 rectangles — trivially cheap
as **one instanced draw call** (WebGL2 / Metal): a per-instance buffer of `(x, y, colour)` per chunk,
re-uploaded only when the chunk version changes.

### 6.2 GPU implementation (same design on WebGL2 and Metal)

Both renderers ([ADR-0007](../../docs/adr/0007-native-clients.md)) follow one design so they can be reasoned about,
profiled and fixed together:

| Element | Design |
|---|---|
| Geometry | One unit quad; every tile is an **instance**. No per-tile vertex data. |
| Colour layer | Per chunk, an instance buffer of `(local_x, local_y, rgba8)`; drawn with one instanced call per chunk. Rebuilt only on chunk version change. |
| Image layer | Per LOD, **texture atlases** (WebGL2: `TEXTURE_2D_ARRAY`; Metal: `texture2d_array`) with fixed-size slots (64 / 256 / 1024 px). Instance data = `(x, y, layer, slot)`. LRU slot eviction. |
| Uniforms | Camera transform (centre, scale, viewport), world-copy offset, gap, and how far the wall is dimmed. |
| Draw order | Background → unlit tiles → colour layer → image layer → lifted tile → the tile everything is about, with its ring and glow. |
| Tile shape | Rounded corners (`tileCornerPx`), so tiny tiles stay square. The fragment shaders compute an anti-aliased rounded-box coverage and blend (premultiplied alpha). |
| Lifted tile | The tile under a hovering mouse or pen, or under a finger resting on the wall (cancelled once the finger pans or pinches), is drawn again on top in one quad, 4 % larger, over a soft shadow. It eases in and out; tiles too small to open on a tap (§7.1) never lift. |
| Light | One tile can have the light (`Wall.setSpotlight`): the rest is dimmed, and the tile has a gold ring and a glow, and a plus while it is offered. An opened tile dims the wall to 42 % of its light, a decision about coins to 25 %. It can show a picture that is on this device only; once that is up it stays on its tile until the published one can be drawn (`Wall.keepUp`). The camera keeps it in the middle of what no sheet or panel covers (`Wall.setInsets`). |
| First view | The part of the wall with the most pictures that still has a free tile in it, 3 tiles wide on a phone (`busiestView`, `firstViewScale`). |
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

Exactly (groups `visible_tiles` and `visible_chunks` in §9):

```
half_w = Vw / (2 × s)            half_h = Vh / (2 × s)
left = x − half_w,  right = x + half_w,  top = y − half_h,  bottom = y + half_h
visible tiles (inclusive, unwrapped): x0 = floor(left), x1 = ceil(right) − 1,
                                      y0 = floor(top),  y1 = ceil(bottom) − 1
per axis:  copies i = floor((x0 − min_x) / W) ..= floor((x1 − min_x) / W),  offset = i × W
           span     = [x0 − offset, x1 − offset] ∩ [min_x, max_x]
           chunks   = floor(span.lo / 32) ..= floor(span.hi / 32),  tiles = span ∩ chunk
draw list = y-spans × x-spans, ordered by (copy_y, cy, copy_x, cx)
```

### 7.1 Hit testing

```
world_x = camera.x + (screen_x − Vw/2) / s
world_y = camera.y + (screen_y − Vh/2) / s
tile    = canonical( floor(world_x), floor(world_y) )
```

A tap selects that tile and opens the detail sheet. A drag beyond a few dp is a pan, never a tap.
On the web, a tap on tiles smaller than 32 dp (`TAP_OPENS_DP`) opens nothing: it zooms in to 64 dp (`TAP_ZOOM_DP`) with the
same spot under the finger, where pictures are clear and a second tap opens the tile. The second tap of a double tap opens
nothing either. The first view is never below 32 dp, so there a tap always opens. The device has the same rule with its own sizes (§7.4).

Zooming to `s'` around a focal point `(fx, fy)` keeps the world point under it fixed: compute `world_x`
as above with the old `s`, then `camera.x' = world_x − (fx − Vw/2) / s'` (likewise `y`). `s'` is clamped
to `[s_min, s_max]` first.

While a sheet is open over the wall (screens under 900 px), a tap on the wall closes it and does nothing else.

On an iPhone the wall runs on under Safari's bars, which blur it (`shell/under-bars.ts`): the canvas is a part of the page, 100 px taller than
the visible screen at both ends, and the page rests scrolled by 100 px. Taps there are Safari's, so those tiles have to be moved first.

### 7.2 Deep links

A tile is shared as `https://baldosa.app/tiles/@{x},{y}` (e.g. `/@12,-4`), optionally with the zoom as
`/@{x},{y},{z}z` (e.g. `/@12,-4,48z`). The path is exactly `/@`, an integer, `,`, an integer, and
optionally `,` and the zoom; each integer is an optional `-` and one or more ASCII digits (leading zeros
allowed) whose value fits in `i32`. The zoom is the tile size in dp: one or more ASCII digits followed by a
lowercase `z`, with a value from 1 to 99999 (link grammar, not a cap: clients clamp it to their zoom
limits). No `+`, spaces, trailing slash or percent-encoding; the query and fragment are ignored.
(The grammar itself never decodes. The web client percent-decodes `location.pathname` once before
parsing, because a host or proxy may hand it `/%403%2C4` for `/@3,4`; Cloudflare's static hosting did.)
Coordinates are kept as written and canonicalised with the current bounds, so `/@1000,3` is valid.
Formatting always writes plain decimal: `/@{x},{y}` or `/@{x},{y},{z}z`. A link without a zoom keeps the
current zoom (the first view's mid zoom on a fresh load).

On the web, opening a deep link centres the camera on the tile, applies its zoom and selects the tile;
selecting a tile pushes its link with the current zoom; panning or zooming with nothing selected rewrites
the URL to the centre tile and zoom (`replaceState`, throttled) marked as a plain view, so a reload
restores the view without selecting anything. Share links for a tile (the tile sheet's share action) stay
`/@{x},{y}`, so the recipient's own zoom applies. The static host must answer `/@…` paths with
`index.html`.

Wheel input on the web: a mouse wheel, trackpad pinch (ctrl+wheel) and Cmd or Ctrl + scroll zoom at the
pointer; a plain two-finger trackpad scroll pans. Zoom is `exp(−deltaY × k)`: `k = 0.002` per pixel for
wheels and scrolls, `k = 0.01` for a trackpad pinch, whose deltas are much smaller.

Keys on the web, with the wall focused: the arrows step from tile to tile (the tile stands out with a gold ring, and the wall moves as little as it must to show it),
Enter opens it, Escape closes. Shift with an arrow, or arrows from too far out to tell tiles apart, move the wall.

On a wide screen a bar replaces the dock: Wall and My tiles on the left, coins and the person on the right, zoom buttons and "Put up a picture" below. A picture can
be dropped on the wall; it is framed in the panel, and the tile follows. Pointing at a picture in *My tiles* takes the wall to it.

### 7.3 Memory budget (client)

| Cache | Bound |
|---|---|
| Chunk data | 256 chunks (LRU) |
| Decoded images | ~150 MB of pixels, LRU by last draw time; L3 images evicted first |

On the web the image budget is split into fixed per-LOD texture-array atlases (L1 64 MB, L2 32 MB,
L3 48 MB); when more tiles are visible than a level's atlas holds, the farthest from the centre are
requested at the next lower level instead ([decision log](../../docs/decision-log.md)).

### 7.4 The wall on mosaic

The device's app ([`mosaic/device/apps/tiles`](../../mosaic/device/apps/tiles)) follows this document with a smaller machine: 480 × 480 pixels, no GPU, one request at a time.
It passes the groups of the vectors that it needs (§9): `wrap`, `canonical`, `chunk_of`, `visible_tiles`, `hit_test`, `camera_recentre` and the lower limit of `zoom_limits`. What differs:

- Zoom has fixed steps of 8, 15, 30, 60, 120 and 240 px for each tile, chosen with the buttons + and -. Below 60 px a tap zooms into that spot, from there on it opens the tile. Pictures are shown from 30 px and scaled to exactly the size of a tile.
- The whole screen is drawn into one picture in software. Empty tiles are dark squares, so that an empty wall is seen.
- Chunks on the screen are kept, 20 at most, and 3.5 MB of pictures. `world.json` and small chunks are also kept in files, so that the wall is there without a network.
- It only looks: renting is on the website.

## 8. Future optimisations

1. **Chunk atlases.** The server renders, per chunk and LOD, one mosaic image (e.g. 32 × 32 thumbnails of
   64 px = one 2048 × 2048 WebP). Zoomed out views then cost one request per chunk instead of up to 1024.
   Regenerated lazily on chunk version change.
2. **Binary chunk format** if JSON parsing shows up in profiles.
3. **Live updates** via Server-Sent Events carrying `{cx, cy, version}` so open clients refresh changed chunks.

## 9. Shared maths and conformance vectors

Everything a client must compute identically lives in `tiles-core::grid` (Rust) and is mirrored in
TypeScript and Swift. `tiles/contracts/grid_vectors.json` is generated from the Rust code by
`baldosa tiles gen-contracts` (`just gen`; CI runs `just gen-check`), and a Rust test re-checks the committed
file against the implementation. Each client runs every case in its own test suite.

**Floats.** Camera, zoom and LOD maths use IEEE-754 binary64 (`number` / `Double`). Implement each
formula with exactly the operations shown in this document, in that order: no fused multiply-add, no
rearranging (`Vw / (2 × s)`, not `Vw / 2 / s`). Every float in the vectors must then match **bit for
bit**: compare with `===` / `==`, not a tolerance. Everything else is integers. Integer inputs never
exceed `2^52 − 1` in magnitude, so JavaScript can implement `wrap` on plain numbers as
`min + (((v − min) % size) + size) % size`.

**File format** (`schema: 1`):

```json
{
  "schema": 1,
  "description": "…",
  "params": { "chunk_size": 32, "lod_thresholds_px": [24, 96, 384], "lod_hysteresis_percent": 10,
              "zoom_out_floor_dp": 4, "zoom_in_max_viewport_percent": 90 },
  "descriptions": { "wrap": "…" },
  "cases": { "wrap": [ { "input": { "v": -9, "min": -8, "size": 16 }, "expected": 7 } ] }
}
```

`params` are the server defaults, for reference; cases that depend on parameters carry their own in
`input.params`. Shared shapes: `bounds = {min_x, max_x, min_y, max_y}` (inclusive),
`camera = {x, y, scale}` (`scale` = `s`, dp per tile), `viewport = {width, height}` (dp),
`tiles = {x0, y0, x1, y1}` (inclusive). An `expected` of `null` means "invalid input". Keys are sorted
alphabetically in the file; order carries no meaning except inside arrays.

| Group | `input` | `expected` |
|---|---|---|
| `wrap` | `v, min, size` | `wrap(v, min, size)` (§3) |
| `canonical` | `bounds, x, y` | `{x, y}`: the canonical tile |
| `chunk_of` | `x, y` | `{cx, cy, local_x, local_y, key}`: chunk, position inside it (`0..32`), `world.json` key `"cx,cy"` |
| `chunk_key` | `cx, cy, version` | `{key, object_key, tiles}`: `"cx,cy"`, `"c/{cx}_{cy}/v{version}.json"`, tiles covered |
| `chunk_key_parse` | `key` | `{cx, cy}` or `null` (same integer rules as deep links) |
| `visible_tiles` | `camera, viewport` | `{rect: {left, top, right, bottom}, tiles}` (§7) |
| `visible_chunks` | `bounds, tiles` | ordered list of `{copy_x, copy_y, offset_x, offset_y, cx, cy, tiles}`, `tiles` canonical (§7) |
| `hit_test` | `bounds, camera, viewport, screen_x, screen_y` | `{world_x, world_y, x, y}` (§7.1) |
| `zoom_at` | `camera, viewport, focal_x, focal_y, scale` | the new `camera` (§7.1) |
| `zoom_limits` | `bounds, viewport, params {zoom_out_floor_dp, zoom_in_max_viewport_percent}, scales[]` | `{min, max, clamped[]}` with `clamped[i] = min(max(scales[i], min), max)` (§4) |
| `camera_recentre` | `bounds, camera` | `{needs_recentre, camera}` (§3) |
| `lod_thresholds` | `params {thresholds_px, hysteresis_percent}` | `{up_px[], down_px[]}` (§6) |
| `lod` | `params, p, current` (`null` = first frame; above the top level = clamp) | level `0..=n` (§6) |
| `lod_sequence` | `params, p[]` | level after each frame, each result fed back as `current` |
| `deep_link_parse` | `path` | `{x, y}` or `null` (§7.2) |
| `deep_link_format` | `x, y` | `"/@x,y"` (§7.2) |

## 10. Open questions

- Is `y` growing downwards acceptable for user-facing coordinates (e.g. in share links)? Alternative: show
  maths-style coordinates (y up) in the UI while storing screen-style. Default: y down everywhere, simplest.
- Initial world size: 16 × 16?
- Should the very first view at `(0, 0)` show the whole world (zoomed out) or a comfortable mid zoom? Default: mid zoom (L1/L2).
