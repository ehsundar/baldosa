/**
 * Pure view maths for the renderer. The full camera (pan, zoom limits, wrapping, LOD) arrives in
 * M1 and will be verified against `contracts/grid_vectors.json`; M0 only needs a static fit.
 */

/** Grid lines start to fade in once the on-screen tile is this many physical pixels (§6). */
export const GRID_LINES_FROM_PX = 12;
/** Physical-pixel range over which grid lines fade from transparent to opaque. */
export const GRID_LINES_FADE_PX = 12;
/** Grid-line width in CSS pixels; drawn as a whole number of physical pixels. */
export const GRID_LINE_WIDTH_CSS_PX = 1;

/** Largest CSS tile size that shows the whole `cols × rows` world inside the viewport. */
export function fitTileSize(
  viewportCssWidth: number,
  viewportCssHeight: number,
  cols: number,
  rows: number,
): number {
  if (cols <= 0 || rows <= 0) return 0;
  return Math.max(0, Math.min(viewportCssWidth / cols, viewportCssHeight / rows));
}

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
 * `ResizeObserver` (`devicePixelContentBoxSize`) and otherwise rounds CSS × dpr.
 */
export function drawingBufferSize(
  cssWidth: number,
  cssHeight: number,
  dpr: number,
  devicePixels?: { width: number; height: number },
): { width: number; height: number } {
  if (devicePixels) {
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
