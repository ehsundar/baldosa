/**
 * Level of detail with hysteresis (tiles/docs/grid-and-rendering.md §6). `p` is the on-screen tile size
 * in physical pixels (`s × devicePixelRatio`). Levels run `0..=n` for `n` thresholds.
 */

export interface LodParams {
  readonly thresholds_px: readonly number[];
  readonly hysteresis_percent: number;
}

export interface LodBands {
  readonly up_px: readonly number[];
  readonly down_px: readonly number[];
}

/** `up = (t × (100 + h)) / 100`, `down = (t × (100 − h)) / 100`: integer product, one division. */
export function lodThresholds(params: LodParams): LodBands {
  const h = params.hysteresis_percent;
  return {
    up_px: params.thresholds_px.map((t) => (t * (100 + h)) / 100),
    down_px: params.thresholds_px.map((t) => (t * (100 - h)) / 100),
  };
}

/** Next level for `p`, given the current level (`null` on the first frame). */
export function selectLod(
  params: LodParams,
  bands: LodBands,
  p: number,
  current: number | null,
): number {
  const maxLevel = params.thresholds_px.length;
  if (current === null) {
    return params.thresholds_px.filter((t) => p >= t).length;
  }
  let level = Math.min(current, maxLevel);
  while (level < maxLevel && p >= (bands.up_px[level] ?? Infinity)) level += 1;
  while (level > 0 && p < (bands.down_px[level - 1] ?? -Infinity)) level -= 1;
  return level;
}

/** Stateful selector used by the renderer: remembers the level between frames. */
export class LodSelector {
  private readonly bands: LodBands;
  private current: number | null = null;

  constructor(private readonly params: LodParams) {
    this.bands = lodThresholds(params);
  }

  get maxLevel(): number {
    return this.params.thresholds_px.length;
  }

  /** The level last returned by `update`, or `null` before the first frame. */
  get level(): number | null {
    return this.current;
  }

  update(p: number): number {
    this.current = selectLod(this.params, this.bands, p, this.current);
    return this.current;
  }
}
