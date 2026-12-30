import { describe, expect, it } from 'vitest';
import { busiestView, nearestFree } from './free';
import type { Bounds, Tile } from './math';

const bounds: Bounds = { min_x: -8, min_y: -8, max_x: 7, max_y: 7 };
const taken = (...tiles: [number, number][]) => {
  const on = new Set(tiles.map(([x, y]) => `${x},${y}`));
  return (t: Tile) => !on.has(`${t.x},${t.y}`);
};

describe('nearestFree', () => {
  it('is the tile itself when that is free', () => {
    expect(nearestFree(bounds, { x: 2, y: 3 }, taken())).toEqual({ x: 2, y: 3 });
  });

  it('prefers one beside a picture among equally near ones', () => {
    const isFree = taken([0, 0], [2, 0]);
    expect(nearestFree(bounds, { x: 0, y: 0 }, isFree)).toEqual({ x: 0, y: -1 });
    expect(nearestFree(bounds, { x: 5, y: 5 }, taken([5, 5], [7, 6]))).toMatchObject({
      x: 5,
      y: 4,
    });
  });

  it('goes over the edge of the world, which wraps', () => {
    const all = [-1, 0, 1].flatMap((dy) => [6, 7].map((x) => [x, dy] as [number, number]));
    expect(nearestFree(bounds, { x: 7, y: 0 }, taken(...all))).toEqual({ x: -8, y: 0 });
  });

  it('skips what was shown before, what is unknown and what is too far', () => {
    const at = { x: 0, y: 0 };
    expect(nearestFree(bounds, at, taken(), { skip: new Set(['0,0']) })).not.toEqual(at);
    expect(nearestFree(bounds, at, () => null)).toBeNull();
    expect(nearestFree(bounds, at, taken([0, 0]), { maxSteps: 0 })).toBeNull();
  });
});

describe('busiestView', () => {
  const crowd: Tile[] = [
    { x: 3, y: 3 },
    { x: 4, y: 3 },
    { x: 3, y: 4 },
  ];

  it('is where most pictures are', () => {
    expect(busiestView(bounds, [{ x: -6, y: -6 }, ...crowd], 3, 3)).toEqual({ x: 3, y: 3 });
  });

  it('has a free tile in view, and is nowhere on an empty wall', () => {
    expect(busiestView(bounds, crowd, 1, 1)).toBeNull();
    expect(busiestView(bounds, [], 3, 5)).toBeNull();
  });
});
