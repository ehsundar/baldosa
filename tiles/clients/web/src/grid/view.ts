/**
 * Small pure helpers for the renderer: grid-line fade, drawing-buffer size, frame-time statistics.
 * The shared camera / wrapping / LOD maths lives in `math.ts` and `lod.ts`.
 */

/** Grid lines start to fade in once the on-screen tile is this many physical pixels (§6). */
export const GRID_LINES_FROM_PX = 12;
/** Physical-pixel range over which grid lines fade from transparent to opaque. */
export const GRID_LINES_FADE_PX = 12;
/** Grid-line width in CSS pixels; drawn as a whole number of physical pixels. */
export const GRID_LINE_WIDTH_CSS_PX = 1;

/** Grid-line opacity in [0, 1] for a tile of `tilePx` physical pixels. */
export function gridLineAlpha(tilePx: number): number {
  if (tilePx <= GRID_LINES_FROM_PX) return 0;
  return Math.min(1, (tilePx - GRID_LINES_FROM_PX) / GRID_LINES_FADE_PX);
}

/**
 * Grid-line width in whole physical pixels (at least one), so lines stay crisp instead of
 * aliasing to every other tile.
 */
export function gridLineWidthPx(dpr: number): number {
  return Math.max(1, Math.round(GRID_LINE_WIDTH_CSS_PX * dpr));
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

/** Tile size (dp) of the first view: the L1/L2 boundary, but never so small that a tap would not open one. */
export function firstViewScale(thresholdsPx: readonly number[], dpr: number): number {
  return Math.max(TAP_OPENS_DP, (thresholdsPx[Math.min(1, thresholdsPx.length - 1)] ?? 1) / dpr);
}
