/**
 * Shared grid maths (tiles/docs/grid-and-rendering.md §3–§7, §9), mirrored from `tiles-core::grid`
 * and checked case by case against `contracts/grid_vectors.json`.
 *
 * Shapes deliberately match the vector file and `world.json` (snake_case bounds, `{x0, y0, x1, y1}`
 * tile ranges, `{x, y, scale}` cameras) so documents and vectors plug in without conversion.
 *
 * Floats: every formula uses exactly the operations of the spec, in that order, on IEEE doubles; do
 * not rearrange (results must match the Rust implementation bit for bit). Integers stay below 2^53.
 */

/** Inclusive world bounds, as in `world.json`. */
export interface Bounds {
  readonly min_x: number;
  readonly max_x: number;
  readonly min_y: number;
  readonly max_y: number;
}

/** Camera centre in world units; `scale` is `s`, the on-screen tile size in dp (CSS px). */
export interface Camera {
  readonly x: number;
  readonly y: number;
  readonly scale: number;
}

/** Viewport size in dp. */
export interface Viewport {
  readonly width: number;
  readonly height: number;
}

/** Inclusive tile range. Empty when `x1 < x0` or `y1 < y0`. */
export interface TileRange {
  readonly x0: number;
  readonly y0: number;
  readonly x1: number;
  readonly y1: number;
}

export interface Tile {
  readonly x: number;
  readonly y: number;
}

export function worldWidth(b: Bounds): number {
  return b.max_x - b.min_x + 1;
}

export function worldHeight(b: Bounds): number {
  return b.max_y - b.min_y + 1;
}

/** `wrap(v, min, size) = min + ((v − min) mod size + size) mod size`, always in `[min, min + size)`. */
export function wrap(v: number, min: number, size: number): number {
  // `+ 0` turns a `-0` remainder into `0`.
  return min + ((((v - min) % size) + size) % size) + 0;
}

/** The canonical tile for any integer world position (§3). */
export function canonical(b: Bounds, x: number, y: number): Tile {
  return { x: wrap(x, b.min_x, worldWidth(b)), y: wrap(y, b.min_y, worldHeight(b)) };
}

/** Floor division by a positive integer, exact for integers below 2^53. */
function floorDiv(v: number, d: number): number {
  return Math.floor(v / d) + 0;
}

export interface ChunkPos {
  readonly cx: number;
  readonly cy: number;
}

/** The `world.json` key of a chunk: `"cx,cy"`. */
export function chunkKey(cx: number, cy: number): string {
  return `${cx},${cy}`;
}

/** The bucket object key of a chunk document: `c/{cx}_{cy}/v{version}.json`. */
export function chunkObjectKey(cx: number, cy: number, version: number): string {
  return `c/${cx}_${cy}/v${version}.json`;
}

/** Chunk of a tile, and the tile's position inside it (§5). */
export function chunkOf(
  x: number,
  y: number,
  chunkSize: number,
): { cx: number; cy: number; local_x: number; local_y: number; key: string } {
  const cx = floorDiv(x, chunkSize);
  const cy = floorDiv(y, chunkSize);
  return {
    cx,
    cy,
    local_x: x - chunkSize * cx,
    local_y: y - chunkSize * cy,
    key: chunkKey(cx, cy),
  };
}

/** Tiles covered by chunk `(cx, cy)`. */
export function chunkTiles(cx: number, cy: number, chunkSize: number): TileRange {
  return {
    x0: chunkSize * cx,
    y0: chunkSize * cy,
    x1: chunkSize * cx + chunkSize - 1,
    y1: chunkSize * cy + chunkSize - 1,
  };
}

const I32_MIN = -2147483648;
const I32_MAX = 2147483647;
const INT_RE = /^-?[0-9]+$/;

/** Parses `-?[0-9]+` within `i32`; anything else is `null`. */
export function parseI32(text: string): number | null {
  if (!INT_RE.test(text)) return null;
  // Strip leading zeros so huge zero-padded inputs stay exact.
  const negative = text.startsWith('-');
  const digits = (negative ? text.slice(1) : text).replace(/^0+(?=[0-9])/, '');
  if (digits.length > 10) return null;
  const value = Number(digits) * (negative ? -1 : 1) + 0;
  return value < I32_MIN || value > I32_MAX ? null : value;
}

/** Parses a `world.json` chunk key `"cx,cy"`; `null` if invalid. */
export function parseChunkKey(key: string): ChunkPos | null {
  const parts = key.split(',');
  if (parts.length !== 2) return null;
  const cx = parseI32(parts[0] ?? '');
  const cy = parseI32(parts[1] ?? '');
  return cx === null || cy === null ? null : { cx, cy };
}

/** Visible world rectangle and unwrapped inclusive tile range (§7). */
export function visibleTiles(
  camera: Camera,
  viewport: Viewport,
): { rect: { left: number; top: number; right: number; bottom: number }; tiles: TileRange } {
  const halfW = viewport.width / (2 * camera.scale);
  const halfH = viewport.height / (2 * camera.scale);
  const left = camera.x - halfW;
  const right = camera.x + halfW;
  const top = camera.y - halfH;
  const bottom = camera.y + halfH;
  return {
    rect: { left, top, right, bottom },
    tiles: {
      x0: Math.floor(left) + 0,
      x1: Math.ceil(right) - 1 + 0,
      y0: Math.floor(top) + 0,
      y1: Math.ceil(bottom) - 1 + 0,
    },
  };
}

/** One chunk of one world copy to draw; `tiles` are canonical. */
export interface ChunkDraw {
  readonly copy_x: number;
  readonly copy_y: number;
  readonly offset_x: number;
  readonly offset_y: number;
  readonly cx: number;
  readonly cy: number;
  readonly tiles: TileRange;
}

interface AxisSpan {
  copy: number;
  offset: number;
  chunk: number;
  lo: number;
  hi: number;
}

function axisSpans(v0: number, v1: number, min: number, size: number, chunkSize: number) {
  const spans: AxisSpan[] = [];
  if (v1 < v0) return spans;
  const max = min + size - 1;
  const firstCopy = floorDiv(v0 - min, size);
  const lastCopy = floorDiv(v1 - min, size);
  for (let copy = firstCopy; copy <= lastCopy; copy++) {
    const offset = copy * size + 0;
    const a0 = Math.max(v0 - offset, min);
    const a1 = Math.min(v1 - offset, max);
    if (a1 < a0) continue;
    const c0 = floorDiv(a0, chunkSize);
    const c1 = floorDiv(a1, chunkSize);
    for (let chunk = c0; chunk <= c1; chunk++) {
      const lo = Math.max(a0, chunk * chunkSize);
      const hi = Math.min(a1, chunk * chunkSize + chunkSize - 1);
      spans.push({ copy, offset, chunk, lo, hi });
    }
  }
  return spans;
}

/** Chunks to draw for an unwrapped visible tile range, ordered by `(copy_y, cy, copy_x, cx)` (§7). */
export function visibleChunks(b: Bounds, tiles: TileRange, chunkSize: number): ChunkDraw[] {
  const xs = axisSpans(tiles.x0, tiles.x1, b.min_x, worldWidth(b), chunkSize);
  const ys = axisSpans(tiles.y0, tiles.y1, b.min_y, worldHeight(b), chunkSize);
  const out: ChunkDraw[] = [];
  for (const sy of ys) {
    for (const sx of xs) {
      out.push({
        copy_x: sx.copy,
        copy_y: sy.copy,
        offset_x: sx.offset,
        offset_y: sy.offset,
        cx: sx.chunk,
        cy: sy.chunk,
        tiles: { x0: sx.lo, x1: sx.hi, y0: sy.lo, y1: sy.hi },
      });
    }
  }
  return out;
}

/** World point and canonical tile under a screen point in dp (§7.1). */
export function hitTest(
  b: Bounds,
  camera: Camera,
  viewport: Viewport,
  screenX: number,
  screenY: number,
): { world_x: number; world_y: number; x: number; y: number } {
  const worldX = camera.x + (screenX - viewport.width / 2) / camera.scale;
  const worldY = camera.y + (screenY - viewport.height / 2) / camera.scale;
  const tile = canonical(b, Math.floor(worldX), Math.floor(worldY));
  return { world_x: worldX, world_y: worldY, x: tile.x, y: tile.y };
}

/** Zooms to `scale` (already clamped) keeping the world point under the focal point fixed (§7.1). */
export function zoomAt(
  camera: Camera,
  viewport: Viewport,
  focalX: number,
  focalY: number,
  scale: number,
): Camera {
  const worldX = camera.x + (focalX - viewport.width / 2) / camera.scale;
  const worldY = camera.y + (focalY - viewport.height / 2) / camera.scale;
  return {
    x: worldX - (focalX - viewport.width / 2) / scale,
    y: worldY - (focalY - viewport.height / 2) / scale,
    scale,
  };
}

export interface ZoomParams {
  readonly zoom_out_floor_dp: number;
  readonly zoom_in_max_viewport_percent: number;
}

/** `[s_min, s_max]` for a world and viewport (§4). */
export function zoomLimits(
  b: Bounds,
  viewport: Viewport,
  params: ZoomParams,
): { min: number; max: number } {
  const min = Math.max(
    Math.max(params.zoom_out_floor_dp, viewport.width / worldWidth(b)),
    viewport.height / worldHeight(b),
  );
  let max = (Math.min(viewport.width, viewport.height) * params.zoom_in_max_viewport_percent) / 100;
  if (max < min) max = min;
  return { min, max };
}

export function clampScale(scale: number, limits: { min: number; max: number }): number {
  return Math.min(Math.max(scale, limits.min), limits.max);
}

/**
 * Whether the camera has strayed more than one world size from the origin, and the re-centred camera
 * (always computed; callers apply it when `needs_recentre`, and on every new world version) (§3).
 */
export function cameraRecentre(
  b: Bounds,
  camera: Camera,
): { needs_recentre: boolean; camera: Camera } {
  const w = worldWidth(b);
  const h = worldHeight(b);
  const needs = Math.abs(camera.x) > w || Math.abs(camera.y) > h;
  return { needs_recentre: needs, camera: canonicaliseCamera(b, camera) };
}

/** `x' = x − floor((x − min_x) / W) × W` (likewise y); used on recentre and on every new world. */
export function canonicaliseCamera(b: Bounds, camera: Camera): Camera {
  const w = worldWidth(b);
  const h = worldHeight(b);
  return {
    x: camera.x - Math.floor((camera.x - b.min_x) / w) * w,
    y: camera.y - Math.floor((camera.y - b.min_y) / h) * h,
    scale: camera.scale,
  };
}
