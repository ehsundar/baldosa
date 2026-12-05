import { describe, expect, it } from 'vitest';
import {
  centredCrop,
  clampCrop,
  cropRange,
  finalCrop,
  maxZoom,
  panCrop,
  scaleCrop,
  sourcePoint,
  viewToSource,
  zoomCropBy,
  zoomCropTo,
  zoomOf,
} from './crop';

const landscape = { width: 4000, height: 3000 };
const portrait = { width: 1080, height: 1920 };
const MIN = 256;

describe('crop maths (source pixels of the oriented original)', () => {
  it('starts with the largest centred square', () => {
    expect(centredCrop(landscape)).toEqual({ x: 500, y: 0, size: 3000 });
    expect(centredCrop(portrait)).toEqual({ x: 0, y: 420, size: 1080 });
  });

  it('ranges from the minimum crop to the short side', () => {
    expect(cropRange(landscape, MIN)).toEqual({ min: 256, max: 3000 });
    // An image smaller than the minimum (refused earlier) still gets a usable range.
    expect(cropRange({ width: 200, height: 300 }, MIN)).toEqual({ min: 200, max: 200 });
  });

  it('clamps size and keeps the square fully inside the image', () => {
    expect(clampCrop({ x: -50, y: -10, size: 5000 }, landscape, MIN)).toEqual({
      x: 0,
      y: 0,
      size: 3000,
    });
    expect(clampCrop({ x: 3900, y: 2900, size: 100 }, landscape, MIN)).toEqual({
      x: 4000 - 256,
      y: 3000 - 256,
      size: 256,
    });
    expect(clampCrop({ x: Number.NaN, y: 10, size: Number.NaN }, portrait, MIN)).toEqual({
      x: 0,
      y: 10,
      size: 1080,
    });
  });

  it('pans within the image', () => {
    const c = { x: 500, y: 0, size: 3000 };
    expect(panCrop(c, 200, 0, landscape, MIN)).toEqual({ x: 700, y: 0, size: 3000 });
    expect(panCrop(c, 2000, 50, landscape, MIN)).toEqual({ x: 1000, y: 0, size: 3000 });
    expect(panCrop(c, -2000, 0, landscape, MIN)).toEqual({ x: 0, y: 0, size: 3000 });
  });

  it('zooms around an anchor, keeping the anchor in place', () => {
    const c = { x: 1000, y: 1000, size: 1000 };
    const anchor = { x: 1250, y: 1500 }; // a quarter across, half down the viewport
    const z = zoomCropTo(c, 500, landscape, MIN, anchor);
    expect(z.size).toBe(500);
    expect((anchor.x - z.x) / z.size).toBeCloseTo(0.25);
    expect((anchor.y - z.y) / z.size).toBeCloseTo(0.5);
    // Default anchor: the centre.
    expect(zoomCropTo(c, 500, landscape, MIN)).toEqual({ x: 1250, y: 1250, size: 500 });
  });

  it('never zooms past the minimum crop or out beyond the short side', () => {
    const c = centredCrop(landscape);
    expect(zoomCropTo(c, 10, landscape, MIN).size).toBe(256);
    expect(zoomCropTo(c, 99_999, landscape, MIN).size).toBe(3000);
    expect(maxZoom(landscape, MIN)).toBeCloseTo(3000 / 256);
    const closest = zoomCropBy(c, 100, landscape, MIN);
    expect(closest.size).toBe(256);
    expect(zoomOf(closest, landscape, MIN)).toBeCloseTo(maxZoom(landscape, MIN));
    expect(zoomOf(zoomCropBy(c, 2, landscape, MIN), landscape, MIN)).toBeCloseTo(2);
  });

  it('maps viewport distances and points to source pixels', () => {
    const c = { x: 100, y: 200, size: 1000 };
    expect(viewToSource(c, 320, 32)).toBeCloseTo(100);
    expect(viewToSource(c, 0, 32)).toBe(0);
    expect(sourcePoint(c, 320, 160, 0)).toEqual({ x: 600, y: 200 });
  });

  it('final crop: integers, at least the minimum, inside the image', () => {
    expect(finalCrop({ x: 499.6, y: 0.4, size: 2999.7 }, landscape, MIN)).toEqual({
      x: 500,
      y: 0,
      size: 3000,
    });
    expect(finalCrop({ x: 3800.2, y: 2900, size: 255.2 }, landscape, MIN)).toEqual({
      x: 3744,
      y: 2744,
      size: 256,
    });
    // Rounding up the size may push the square out: the origin is pulled back in.
    expect(finalCrop({ x: 1000.5, y: 0, size: 2999.6 }, landscape, MIN)).toEqual({
      x: 1000,
      y: 0,
      size: 3000,
    });
    const f = finalCrop({ x: 12.34, y: 56.78, size: 300.5 }, portrait, MIN);
    for (const v of Object.values(f)) expect(Number.isInteger(v)).toBe(true);
  });

  it('scales a crop to a downscaled upload', () => {
    expect(scaleCrop({ x: 1000, y: 500, size: 2000 }, 0.5)).toEqual({ x: 500, y: 250, size: 1000 });
  });
});
