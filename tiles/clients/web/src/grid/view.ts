/**
 * Small pure helpers for the renderer: the tile's shape, drawing-buffer size, frame-time statistics.
 * The shared camera / wrapping / LOD maths lives in `math.ts` and `lod.ts`.
 */

/** The gap between two tiles, as a fraction of a tile's place on the grid: 5 % of the tile itself. */
export const TILE_GAP_FRACTION = 0.05 / 1.05;
/** Tile corner radius as a fraction of its place on the grid: 9 % of the tile itself. */
export const TILE_CORNER_FRACTION = 0.09 / 1.05;
/** Tiles smaller than this (physical px) touch: a gap would only shimmer. */
export const GAP_FROM_PX = 6;
export const GAP_FULL_PX = 14;

/** The gap in physical px between tiles whose place is `tilePx` wide. */
export function tileGapPx(tilePx: number): number {
  const t = Math.min(1, Math.max(0, (tilePx - GAP_FROM_PX) / (GAP_FULL_PX - GAP_FROM_PX)));
  return tilePx * TILE_GAP_FRACTION * t;
}

/** Below this size (dp) a tile is drawn as its main colour. */
export const PICTURE_FROM_DP = 28;
/** From this size (dp) on it is all picture. */
export const PICTURE_FULL_DP = 40;

/** How much of the picture shows over the colour of a tile of `dp`, 0 … 1. */
export function pictureAlpha(dp: number): number {
  return Math.min(1, Math.max(0, (dp - PICTURE_FROM_DP) / (PICTURE_FULL_DP - PICTURE_FROM_DP)));
}

/**
 * Drawing-buffer size for a CSS box. Prefers the exact device-pixel size reported by
 * `ResizeObserver` (`devicePixelContentBoxSize`) when it agrees with CSS × dpr to within a pixel or
 * so (snapping), and otherwise rounds CSS × dpr. Emulated device scale factors (headless Chrome,
 * devtools) report a device-pixel box at dpr 1, which would render at half resolution.
 */
export function drawingBufferSize(
  cssWidth: number,
  cssHeight: number,
  dpr: number,
  devicePixels?: { width: number; height: number },
): { width: number; height: number } {
  const agrees = (dp: number, css: number): boolean => Math.abs(dp - css * dpr) <= dpr + 1;
  if (
    devicePixels &&
    agrees(devicePixels.width, cssWidth) &&
    agrees(devicePixels.height, cssHeight)
  ) {
    return { width: Math.max(1, devicePixels.width), height: Math.max(1, devicePixels.height) };
  }
  return {
    width: Math.max(1, Math.round(cssWidth * dpr)),
    height: Math.max(1, Math.round(cssHeight * dpr)),
  };
}

/** Mean / p50 / p95 / max of frame-time samples in milliseconds. */
export function summariseFrameTimes(samples: readonly number[]): {
  frames: number;
  meanMs: number;
  p50Ms: number;
  p95Ms: number;
  maxMs: number;
} {
  if (samples.length === 0) return { frames: 0, meanMs: 0, p50Ms: 0, p95Ms: 0, maxMs: 0 };
  const sorted = [...samples].sort((a, b) => a - b);
  const pick = (q: number): number =>
    sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
  const sum = sorted.reduce((acc, v) => acc + v, 0);
  return {
    frames: sorted.length,
    meanMs: sum / sorted.length,
    p50Ms: pick(0.5),
    p95Ms: pick(0.95),
    maxMs: sorted[sorted.length - 1] ?? 0,
  };
}

/** Tiles at least this large (dp) open on a tap, and lift under a pointer. A tap on smaller ones zooms in. */
export const TAP_OPENS_DP = 32;
/** The tile size (dp) a tap on small tiles zooms to: large enough to see what a picture is. */
export const TAP_ZOOM_DP = 64;
/** Another tap this soon after one that zoomed belongs to it (a double tap), and opens nothing. */
export const TAP_ZOOM_REPEAT_MS = 350;

/**
 * Whether a tap opens a tile of this size (dp; rounded, like the zoom in the address), this long after a
 * tap that zoomed in. One that does not zooms in.
 */
export function tapOpens(scale: number, sinceZoomMs = Number.POSITIVE_INFINITY): boolean {
  return Math.round(scale) >= TAP_OPENS_DP && sinceZoomMs >= TAP_ZOOM_REPEAT_MS;
}

/** Tile size (dp) of the first view: about three pictures across a phone. */
export const FIRST_VIEW_DP = 118;
/** …and with more room. */
export const FIRST_VIEW_WIDE_DP = 155;
const WIDE_DP = 900;

export function firstViewScale(widthDp: number): number {
  return widthDp >= WIDE_DP ? FIRST_VIEW_WIDE_DP : FIRST_VIEW_DP;
}

/** What covers the wall, and how close to the edges a tile may stand (dp). */
export interface Uncovered {
  readonly top: number;
  readonly right: number;
  readonly bottom: number;
  readonly left: number;
}

/**
 * How far (in tiles) the camera moves at least, so that a tile lies inside what is not covered. `rel` is its
 * top left corner relative to the camera, in tiles.
 */
export function nudgeInto(
  rel: { readonly x: number; readonly y: number },
  scale: number,
  size: { readonly width: number; readonly height: number },
  edges: Uncovered,
): { x: number; y: number } {
  const along = (start: number, length: number, before: number, after: number): number => {
    const from = start * scale + length / 2;
    const over = from + scale - (length - after);
    if (from < before) return (from - before) / scale;
    // Never so far that its start leaves the other side.
    return over > 0 ? Math.min(over, from - before) / scale : 0;
  };
  return {
    x: along(rel.x, size.width, edges.left, edges.right),
    y: along(rel.y, size.height, edges.top, edges.bottom),
  };
}
