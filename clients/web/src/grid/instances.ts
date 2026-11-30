/**
 * Per-instance data for the colour layer (docs/03-grid-and-rendering.md §6.2).
 *
 * One unit quad is shared by every tile; each tile is an instance carrying its integer tile
 * coordinates and an RGBA8 colour. Layout of one instance (little-endian, 8 bytes):
 *
 * | offset | type      | attribute  |
 * |--------|-----------|------------|
 * | 0      | int16     | tile x     |
 * | 2      | int16     | tile y     |
 * | 4      | uint8 × 4 | rgba (normalised in the shader) |
 *
 * Tile coordinates are chunk-relative in M1; for the M0 test pattern they are absolute, which int16
 * covers comfortably.
 */
export const INSTANCE_STRIDE_BYTES = 8;
export const INSTANCE_OFFSET_TILE = 0;
export const INSTANCE_OFFSET_COLOUR = 4;

/** An RGBA colour with 8-bit channels. */
export type Rgba8 = readonly [r: number, g: number, b: number, a: number];

/** Writes one instance at index `i`. */
export function writeInstance(view: DataView, i: number, x: number, y: number, rgba: Rgba8): void {
  const base = i * INSTANCE_STRIDE_BYTES;
  view.setInt16(base + INSTANCE_OFFSET_TILE, x, true);
  view.setInt16(base + INSTANCE_OFFSET_TILE + 2, y, true);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR, rgba[0]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 1, rgba[1]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 2, rgba[2]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 3, rgba[3]);
}

/** Reads one instance back (used by tests and debugging). */
export function readInstance(
  view: DataView,
  i: number,
): { x: number; y: number; rgba: [number, number, number, number] } {
  const base = i * INSTANCE_STRIDE_BYTES;
  return {
    x: view.getInt16(base + INSTANCE_OFFSET_TILE, true),
    y: view.getInt16(base + INSTANCE_OFFSET_TILE + 2, true),
    rgba: [
      view.getUint8(base + INSTANCE_OFFSET_COLOUR),
      view.getUint8(base + INSTANCE_OFFSET_COLOUR + 1),
      view.getUint8(base + INSTANCE_OFFSET_COLOUR + 2),
      view.getUint8(base + INSTANCE_OFFSET_COLOUR + 3),
    ],
  };
}

/** Inclusive world bounds, as in `world.json`. */
export interface WorldBounds {
  readonly minX: number;
  readonly maxX: number;
  readonly minY: number;
  readonly maxY: number;
}

/** A `cols × rows` world whose centre is the origin (for even sizes, (0, 0) is just below-right of it). */
export function centredWorld(cols: number, rows: number): WorldBounds {
  const minX = -Math.floor(cols / 2);
  const minY = -Math.floor(rows / 2);
  return { minX, maxX: minX + cols - 1, minY, maxY: minY + rows - 1 };
}

export function worldWidth(b: WorldBounds): number {
  return b.maxX - b.minX + 1;
}

export function worldHeight(b: WorldBounds): number {
  return b.maxY - b.minY + 1;
}

/**
 * Builds the M0 test pattern: every tile in the bounds, coloured by a hue sweep across x and a
 * light/dark checker, with the origin tile picked out in white so orientation (y grows downwards)
 * is visible at a glance.
 */
export function buildTestPattern(bounds: WorldBounds): { data: ArrayBuffer; count: number } {
  const w = worldWidth(bounds);
  const h = worldHeight(bounds);
  const count = w * h;
  const data = new ArrayBuffer(count * INSTANCE_STRIDE_BYTES);
  const view = new DataView(data);
  let i = 0;
  for (let y = bounds.minY; y <= bounds.maxY; y++) {
    for (let x = bounds.minX; x <= bounds.maxX; x++) {
      writeInstance(view, i++, x, y, testPatternColour(bounds, x, y));
    }
  }
  return { data, count };
}

export function testPatternColour(bounds: WorldBounds, x: number, y: number): Rgba8 {
  if (x === 0 && y === 0) return [255, 255, 255, 255];
  const hue = (x - bounds.minX) / worldWidth(bounds);
  const shade = (y - bounds.minY) / worldHeight(bounds);
  const checker = (x + y) % 2 === 0;
  const lightness = (checker ? 0.55 : 0.4) - shade * 0.15;
  return hslToRgba8(hue, 0.65, lightness);
}

/** HSL in [0, 1] to opaque RGBA8. */
export function hslToRgba8(h: number, s: number, l: number): Rgba8 {
  const a = s * Math.min(l, 1 - l);
  const channel = (n: number): number => {
    const k = (n + h * 12) % 12;
    const v = l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(v * 255);
  };
  return [channel(0), channel(8), channel(4), 255];
}
