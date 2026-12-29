/**
 * Per-instance data (tiles/docs/grid-and-rendering.md §6.2).
 *
 * Colour layer, one buffer per chunk, rebuilt only when the chunk version changes (8 bytes,
 * little-endian):
 *
 * | offset | type      | attribute                         |
 * |--------|-----------|-----------------------------------|
 * | 0      | int16 × 2 | tile position inside the chunk    |
 * | 4      | uint8 × 4 | rgba (normalised in the shader)   |
 *
 * Image layer, rebuilt per frame for the visible tiles (12 bytes):
 *
 * | offset | type        | attribute                                   |
 * |--------|-------------|---------------------------------------------|
 * | 0      | float32 × 2 | tile top-left relative to the camera (world) |
 * | 8      | uint16 × 2  | atlas layer, slot                           |
 */
import type { ChunkTile } from './docs';

export const INSTANCE_STRIDE_BYTES = 8;
export const INSTANCE_OFFSET_TILE = 0;
export const INSTANCE_OFFSET_COLOUR = 4;

export const IMAGE_INSTANCE_STRIDE_BYTES = 12;
export const IMAGE_INSTANCE_OFFSET_POS = 0;
export const IMAGE_INSTANCE_OFFSET_SLOT = 8;

/** An RGBA colour with 8-bit channels. */
export type Rgba8 = readonly [r: number, g: number, b: number, a: number];

/** Writes one colour instance at index `i`. */
export function writeInstance(view: DataView, i: number, x: number, y: number, rgba: Rgba8): void {
  const base = i * INSTANCE_STRIDE_BYTES;
  view.setInt16(base + INSTANCE_OFFSET_TILE, x, true);
  view.setInt16(base + INSTANCE_OFFSET_TILE + 2, y, true);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR, rgba[0]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 1, rgba[1]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 2, rgba[2]);
  view.setUint8(base + INSTANCE_OFFSET_COLOUR + 3, rgba[3]);
}

/** Reads one colour instance back (tests and debugging). */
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

/** `#RRGGBB` → opaque RGBA8 (the chunk parser has already validated the format). */
export function accentToRgba8(hex: string): Rgba8 {
  const n = parseInt(hex.slice(1, 7), 16);
  if (!Number.isFinite(n)) return [0, 0, 0, 255];
  return [(n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff, 255];
}

/** Colour-layer instances for one chunk: one per occupied or taken tile, at its chunk-local position. */
export function buildChunkInstances(
  byLocal: ReadonlyMap<number, ChunkTile>,
  taken: ReadonlySet<number>,
  takenColour: string,
  chunkSize: number,
): { data: ArrayBuffer; count: number } {
  const count = byLocal.size + taken.size;
  const data = new ArrayBuffer(count * INSTANCE_STRIDE_BYTES);
  const view = new DataView(data);
  let i = 0;
  for (const [local, tile] of byLocal) {
    writeInstance(
      view,
      i++,
      local % chunkSize,
      Math.floor(local / chunkSize),
      accentToRgba8(tile.accent),
    );
  }
  const plain = accentToRgba8(takenColour);
  for (const local of taken) {
    writeInstance(view, i++, local % chunkSize, Math.floor(local / chunkSize), plain);
  }
  return { data, count };
}

/** Growable per-frame buffer of image instances for one atlas. */
export class ImageInstances {
  private buffer = new ArrayBuffer(IMAGE_INSTANCE_STRIDE_BYTES * 256);
  private f32 = new Float32Array(this.buffer);
  private u16 = new Uint16Array(this.buffer);
  count = 0;

  reset(): void {
    this.count = 0;
  }

  push(relX: number, relY: number, layer: number, slot: number): void {
    if ((this.count + 1) * IMAGE_INSTANCE_STRIDE_BYTES > this.buffer.byteLength) {
      const next = new ArrayBuffer(this.buffer.byteLength * 2);
      new Uint8Array(next).set(new Uint8Array(this.buffer));
      this.buffer = next;
      this.f32 = new Float32Array(next);
      this.u16 = new Uint16Array(next);
    }
    const f = (this.count * IMAGE_INSTANCE_STRIDE_BYTES) / 4;
    this.f32[f] = relX;
    this.f32[f + 1] = relY;
    const u = (this.count * IMAGE_INSTANCE_STRIDE_BYTES + IMAGE_INSTANCE_OFFSET_SLOT) / 2;
    this.u16[u] = layer;
    this.u16[u + 1] = slot;
    this.count += 1;
  }

  /** The filled part, ready for `bufferData`. */
  view(): Uint8Array {
    return new Uint8Array(this.buffer, 0, this.count * IMAGE_INSTANCE_STRIDE_BYTES);
  }
}
