/**
 * Image atlases (tiles/docs/grid-and-rendering.md §6.2, §7.3): one `TEXTURE_2D_ARRAY` per LOD with
 * fixed-size slots (the level's variant size from `limits.images.variant_sizes_px`, by default
 * 64 / 256 / 1024 px), slots evicted least-recently-drawn first.
 *
 * Budget: §7.3 allows ~150 MB of decoded pixels. Each layer is `ATLAS_LAYER_PX`² RGBA8 (16 MB), and
 * `ATLAS_LAYERS` splits 9 layers (144 MB) across the levels. Tiles beyond a level's capacity fall back
 * to the next lower level, nearest the centre first (`planImageLevels`).
 */
/** Edge of one atlas layer in px. WebGL2 guarantees `MAX_TEXTURE_SIZE ≥ 2048`. */
export const ATLAS_LAYER_PX = 2048;
/** Layers per LOD level 1..3 (index 0 unused): 64 + 32 + 48 MB = 144 MB ≤ the §7.3 budget. */
export const ATLAS_LAYERS = [0, 4, 2, 3] as const;

export interface AtlasLayout {
  readonly level: number;
  readonly slotPx: number;
  readonly slotsPerRow: number;
  readonly slotsPerLayer: number;
  readonly layers: number;
  readonly capacity: number;
}

/** Layout of the atlas for LOD `level` (1..3) whose slots hold `slotPx`-sized variants. */
export function atlasLayout(
  level: number,
  slotPx: number,
  layerPx = ATLAS_LAYER_PX,
  maxLayers = 256,
): AtlasLayout {
  if (level < 1 || level >= ATLAS_LAYERS.length) throw new RangeError(`No atlas for LOD ${level}.`);
  if (!Number.isInteger(slotPx) || slotPx <= 0 || slotPx > layerPx) {
    throw new RangeError(`Image variant of ${slotPx} px does not fit a ${layerPx} px atlas layer.`);
  }
  const slotsPerRow = Math.max(1, Math.floor(layerPx / slotPx));
  const slotsPerLayer = slotsPerRow * slotsPerRow;
  const layers = Math.min(ATLAS_LAYERS[level as 1 | 2 | 3], maxLayers);
  return { level, slotPx, slotsPerRow, slotsPerLayer, layers, capacity: slotsPerLayer * layers };
}

/** LRU slot allocation for one atlas. Pure bookkeeping; the renderer owns the texture. */
export class SlotAllocator {
  private readonly slotOf = new Map<string, number>();
  private readonly keyOf: (string | undefined)[];
  private readonly lastUsed: Float64Array;
  private clock = 0;
  private free: number[];

  constructor(readonly capacity: number) {
    this.keyOf = new Array<string | undefined>(capacity);
    this.lastUsed = new Float64Array(capacity);
    this.free = Array.from({ length: capacity }, (_, i) => capacity - 1 - i);
  }

  get size(): number {
    return this.slotOf.size;
  }

  has(key: string): boolean {
    return this.slotOf.has(key);
  }

  /** The slot holding `key`, marking it used now. */
  use(key: string): number | undefined {
    const slot = this.slotOf.get(key);
    if (slot !== undefined) this.lastUsed[slot] = ++this.clock;
    return slot;
  }

  /** A slot for `key`: a free one, or the least recently used (whose key is returned as evicted). */
  acquire(key: string): { slot: number; evicted: string | undefined } {
    const existing = this.slotOf.get(key);
    if (existing !== undefined) {
      this.lastUsed[existing] = ++this.clock;
      return { slot: existing, evicted: undefined };
    }
    let slot = this.free.pop();
    let evicted: string | undefined;
    if (slot === undefined) {
      slot = 0;
      for (let i = 1; i < this.capacity; i++) {
        if ((this.lastUsed[i] ?? 0) < (this.lastUsed[slot] ?? 0)) slot = i;
      }
      evicted = this.keyOf[slot];
      if (evicted !== undefined) this.slotOf.delete(evicted);
    }
    this.keyOf[slot] = key;
    this.slotOf.set(key, slot);
    this.lastUsed[slot] = ++this.clock;
    return { slot, evicted };
  }

  clear(): void {
    this.slotOf.clear();
    this.keyOf.fill(undefined);
    this.lastUsed.fill(0);
    this.free = Array.from({ length: this.capacity }, (_, i) => this.capacity - 1 - i);
  }
}

/**
 * Assigns a wanted image level to each tile, nearest first: the target level while it has capacity,
 * then the next lower level, down to 0 (colour only). `capacities[level]` is the slot count; a
 * `headroom` fraction is kept free so newly wanted images never evict ones still on screen.
 */
export function planImageLevels(
  count: number,
  target: number,
  capacities: readonly number[],
  headroom = 0.9,
): Uint8Array {
  const levels = new Uint8Array(count);
  let level = target;
  let left = Math.floor((capacities[level] ?? 0) * headroom);
  for (let i = 0; i < count; i++) {
    while (level > 0 && left <= 0) {
      level -= 1;
      left = Math.floor((capacities[level] ?? 0) * headroom);
    }
    if (level === 0) break;
    levels[i] = level;
    left -= 1;
  }
  return levels;
}
