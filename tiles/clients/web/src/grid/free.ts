/**
 * Finding places on the wall: a free tile near a point, and the busiest part of the wall that still has
 * room (the first view). Pure: what is on the wall is passed in.
 */
import { canonical, worldHeight, worldWidth, type Bounds, type Tile } from './math';

/** `true` free, `false` not; `null` when it is not known yet. */
export type IsFree = (tile: Tile) => boolean | null;

const keyOf = (t: Tile): string => `${t.x},${t.y}`;

/** The tiles at exactly `r` steps from (0, 0), a diagonal being one step, nearest first. */
function ring(r: number): Tile[] {
  if (r === 0) return [{ x: 0, y: 0 }];
  const out: Tile[] = [];
  for (let i = -r; i <= r; i++) {
    out.push({ x: i, y: -r }, { x: i, y: r });
    if (i > -r && i < r) out.push({ x: -r, y: i }, { x: r, y: i });
  }
  return out.sort(
    (a, b) => a.x * a.x + a.y * a.y - (b.x * b.x + b.y * b.y) || a.y - b.y || a.x - b.x,
  );
}

const NEIGHBOURS: readonly Tile[] = [
  { x: 1, y: 0 },
  { x: -1, y: 0 },
  { x: 0, y: 1 },
  { x: 0, y: -1 },
];

/**
 * The free tile nearest `from` that is not in `skip` (canonical `"x,y"`), at most `maxSteps` away. One
 * with a picture beside it wins over an equally near one with none. `null` when there is none known.
 */
export function nearestFree(
  bounds: Bounds,
  from: Tile,
  isFree: IsFree,
  opts: { readonly skip?: ReadonlySet<string>; readonly maxSteps?: number } = {},
): Tile | null {
  const reach = Math.floor(Math.max(worldWidth(bounds), worldHeight(bounds)) / 2);
  const max = Math.min(opts.maxSteps ?? reach, reach);
  for (let r = 0; r <= max; r++) {
    let alone: Tile | null = null;
    for (const d of ring(r)) {
      const t = canonical(bounds, from.x + d.x, from.y + d.y);
      if (opts.skip?.has(keyOf(t)) || isFree(t) !== true) continue;
      const company = NEIGHBOURS.some(
        (n) => isFree(canonical(bounds, t.x + n.x, t.y + n.y)) === false,
      );
      if (company) return t;
      alone ??= t;
    }
    if (alone) return alone;
  }
  return null;
}

/**
 * The centre of the `cols` × `rows` window with the most tiles that are not free, but at least one that
 * is. Only windows around one of `taken` are looked at; the first of equals wins. `null` without any.
 */
export function busiestView(
  bounds: Bounds,
  taken: readonly Tile[],
  cols: number,
  rows: number,
): Tile | null {
  const on = new Set(taken.map((t) => keyOf(canonical(bounds, t.x, t.y))));
  const halfW = Math.floor(Math.max(1, cols) / 2);
  const halfH = Math.floor(Math.max(1, rows) / 2);
  const size = (2 * halfW + 1) * (2 * halfH + 1);
  let best: { tile: Tile; count: number } | null = null;
  for (const t of taken) {
    let count = 0;
    for (let y = t.y - halfH; y <= t.y + halfH; y++)
      for (let x = t.x - halfW; x <= t.x + halfW; x++)
        if (on.has(keyOf(canonical(bounds, x, y)))) count += 1;
    if (count < size && (!best || count > best.count)) best = { tile: t, count };
  }
  return best ? canonical(bounds, best.tile.x, best.tile.y) : null;
}
