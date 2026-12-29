import { describe, expect, it } from 'vitest';
import {
  TAP_ZOOM_DP,
  drawingBufferSize,
  firstViewScale,
  gridLineAlpha,
  gridLineWidthPx,
  summariseFrameTimes,
  tapOpens,
} from './view';
import { tileCornerPx } from './renderer';

describe('grid lines', () => {
  it('are invisible up to 12 physical pixels and fade in over the next 12', () => {
    expect(gridLineAlpha(11.9)).toBe(0);
    expect(gridLineAlpha(12)).toBe(0);
    expect(gridLineAlpha(18)).toBeCloseTo(0.5);
    expect(gridLineAlpha(24)).toBe(1);
    expect(gridLineAlpha(500)).toBe(1);
  });

  it('are a whole number of physical pixels, never thinner than one', () => {
    expect(gridLineWidthPx(1)).toBe(1);
    expect(gridLineWidthPx(1.25)).toBe(1);
    expect(gridLineWidthPx(2)).toBe(2);
    expect(gridLineWidthPx(3)).toBe(3);
  });
});

describe('drawingBufferSize', () => {
  it('prefers exact device-pixel sizes', () => {
    expect(drawingBufferSize(100.5, 50, 2, { width: 201, height: 100 })).toEqual({
      width: 201,
      height: 100,
    });
  });

  it('ignores a device-pixel box that disagrees with CSS × dpr (emulated dpr)', () => {
    expect(drawingBufferSize(1440, 900, 2, { width: 1440, height: 900 })).toEqual({
      width: 2880,
      height: 1800,
    });
  });

  it('rounds CSS size × dpr and never returns zero', () => {
    expect(drawingBufferSize(100.4, 50.2, 1.5)).toEqual({ width: 151, height: 75 });
    expect(drawingBufferSize(0, 0, 2)).toEqual({ width: 1, height: 1 });
  });
});

describe('summariseFrameTimes', () => {
  it('reports mean and percentiles', () => {
    const samples = Array.from({ length: 100 }, (_, i) => i + 1);
    expect(summariseFrameTimes(samples)).toEqual({
      frames: 100,
      meanMs: 50.5,
      p50Ms: 51,
      p95Ms: 96,
      maxMs: 100,
    });
  });
});

describe('tileCornerPx', () => {
  it('is a tenth of the tile, capped at 10 dp, so tiny tiles stay square', () => {
    expect(tileCornerPx(40, 1)).toBeCloseTo(4);
    expect(tileCornerPx(400, 1)).toBe(10);
    expect(tileCornerPx(400, 2)).toBe(20);
    expect(tileCornerPx(4, 2)).toBeCloseTo(0.4);
  });
});

describe('a tap on the wall', () => {
  it('opens tiles from 32 dp on, and a tap that zoomed in leads there', () => {
    expect(tapOpens(4)).toBe(false);
    expect(tapOpens(31.4)).toBe(false);
    expect(tapOpens(31.6)).toBe(true); // the address says 32z
    expect(tapOpens(TAP_ZOOM_DP)).toBe(true);
  });

  it('opens nothing with the second half of a double tap that zoomed in', () => {
    expect(tapOpens(TAP_ZOOM_DP, 200)).toBe(false);
    expect(tapOpens(TAP_ZOOM_DP, 400)).toBe(true);
    expect(tapOpens(4, 400)).toBe(false);
  });

  it('opens a tile in the first view on every screen density', () => {
    expect(firstViewScale([24, 96, 384], 1)).toBe(96);
    expect(firstViewScale([24, 96, 384], 2)).toBe(48);
    expect(firstViewScale([24, 96, 384], 3)).toBe(32);
    for (const dpr of [1, 1.5, 2, 2.625, 3, 3.5, 4]) {
      expect(tapOpens(firstViewScale([24, 96, 384], dpr))).toBe(true);
    }
  });
});
