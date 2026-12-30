import { describe, expect, it } from 'vitest';
import {
  nudgeInto,
  TAP_ZOOM_DP,
  drawingBufferSize,
  firstViewScale,
  pictureAlpha,
  summariseFrameTimes,
  tapOpens,
  tileGapPx,
} from './view';
import { tileCornerPx } from './renderer';

describe('the shape of a tile', () => {
  it('has a gap of 5 % and corners of 9 % of the tile itself', () => {
    const place = 105;
    expect(tileGapPx(place)).toBeCloseTo(5);
    expect(tileCornerPx(place)).toBeCloseTo(9);
  });

  it('closes the gap on tiny tiles, where it would only shimmer', () => {
    expect(tileGapPx(4)).toBe(0);
    expect(tileGapPx(10)).toBeLessThan(10 * (5 / 105));
  });

  it('shows the main colour below 28 dp, then more and more of the picture', () => {
    expect(pictureAlpha(27)).toBe(0);
    expect(pictureAlpha(34)).toBeCloseTo(0.5);
    expect(pictureAlpha(64)).toBe(1);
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

  it('opens a tile in the first view, which shows about three across a phone', () => {
    expect(390 / firstViewScale(390)).toBeCloseTo(3.3, 1);
    expect(firstViewScale(1440)).toBeGreaterThan(firstViewScale(390));
    expect(tapOpens(firstViewScale(320))).toBe(true);
  });
});

describe('the tile the arrow keys are on', () => {
  const size = { width: 1000, height: 800 };
  const edges = { top: 96, right: 24, bottom: 24, left: 24 };

  it('leaves the wall where it is while the tile is in view', () => {
    expect(nudgeInto({ x: -0.5, y: -0.5 }, 100, size, edges)).toEqual({ x: 0, y: 0 });
  });

  it('moves the wall just far enough otherwise', () => {
    // Its right edge would be at 1050; 976 is as far as it may go.
    expect(nudgeInto({ x: 4.5, y: 0 }, 100, size, edges).x).toBeCloseTo(0.74);
    // Under the bar at the top.
    expect(nudgeInto({ x: 0, y: -3.5 }, 100, size, edges).y).toBeCloseTo(-0.46);
    // A panel takes the right side.
    expect(nudgeInto({ x: 1, y: 0 }, 100, size, { ...edges, right: 464 }).x).toBeCloseTo(1.64);
  });

  it('keeps the start of a tile that is larger than what is left', () => {
    const by = nudgeInto({ x: 0, y: 0 }, 1200, size, edges);
    expect(by.x).toBeCloseTo((500 - 24) / 1200);
  });
});
