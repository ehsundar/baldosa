import { describe, expect, it } from 'vitest';
import {
  INSTANCE_OFFSET_COLOUR,
  INSTANCE_OFFSET_TILE,
  INSTANCE_STRIDE_BYTES,
  buildTestPattern,
  centredWorld,
  hslToRgba8,
  readInstance,
  writeInstance,
} from './instances';

describe('instance layout', () => {
  it('packs int16 x, int16 y and rgba8 into 8 bytes', () => {
    expect(INSTANCE_STRIDE_BYTES).toBe(8);
    expect(INSTANCE_OFFSET_TILE).toBe(0);
    expect(INSTANCE_OFFSET_COLOUR).toBe(4);
  });

  it('writes little-endian values at the documented offsets', () => {
    const view = new DataView(new ArrayBuffer(INSTANCE_STRIDE_BYTES * 2));
    writeInstance(view, 1, -3, 300, [10, 20, 30, 255]);
    const bytes = new Uint8Array(view.buffer, INSTANCE_STRIDE_BYTES, INSTANCE_STRIDE_BYTES);
    // -3 as int16 LE = 0xFFFD; 300 = 0x012C.
    expect([...bytes]).toEqual([0xfd, 0xff, 0x2c, 0x01, 10, 20, 30, 255]);
    expect(readInstance(view, 1)).toEqual({ x: -3, y: 300, rgba: [10, 20, 30, 255] });
  });
});

describe('centredWorld', () => {
  it('centres even and odd sizes on the origin', () => {
    expect(centredWorld(64, 64)).toEqual({ minX: -32, maxX: 31, minY: -32, maxY: 31 });
    expect(centredWorld(5, 3)).toEqual({ minX: -2, maxX: 2, minY: -1, maxY: 1 });
  });
});

describe('buildTestPattern', () => {
  const bounds = { minX: -32, maxX: 31, minY: -32, maxY: 31 };

  it('emits one instance per tile of a 64 × 64 world, row-major from the top-left', () => {
    const { data, count } = buildTestPattern(bounds);
    expect(count).toBe(64 * 64);
    expect(data.byteLength).toBe(count * INSTANCE_STRIDE_BYTES);
    const view = new DataView(data);
    expect(readInstance(view, 0)).toMatchObject({ x: -32, y: -32 });
    expect(readInstance(view, 1)).toMatchObject({ x: -31, y: -32 });
    expect(readInstance(view, count - 1)).toMatchObject({ x: 31, y: 31 });
  });

  it('marks the origin tile in white and keeps every tile opaque', () => {
    const { data, count } = buildTestPattern(bounds);
    const view = new DataView(data);
    for (let i = 0; i < count; i++) {
      const inst = readInstance(view, i);
      if (inst.x === 0 && inst.y === 0) expect(inst.rgba).toEqual([255, 255, 255, 255]);
      expect(inst.rgba[3]).toBe(255);
    }
  });
});

describe('hslToRgba8', () => {
  it('converts primaries', () => {
    expect(hslToRgba8(0, 1, 0.5)).toEqual([255, 0, 0, 255]);
    expect(hslToRgba8(1 / 3, 1, 0.5)).toEqual([0, 255, 0, 255]);
    expect(hslToRgba8(2 / 3, 1, 0.5)).toEqual([0, 0, 255, 255]);
  });
});
