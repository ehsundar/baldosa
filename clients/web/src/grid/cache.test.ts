import { describe, expect, it, vi } from 'vitest';
import { ATLAS_LAYER_PX, SlotAllocator, atlasLayout, planImageLevels } from './atlas';
import { ImageLoader, type ImageRequest } from './images';
import { LodSelector } from './lod';
import { LruMap } from './lru';

describe('LruMap', () => {
  it('evicts the least recently used entry and reports it', () => {
    const evicted: string[] = [];
    const lru = new LruMap<string, number>(2, (k) => evicted.push(k));
    lru.set('a', 1);
    lru.set('b', 2);
    lru.get('a');
    lru.set('c', 3);
    expect(evicted).toEqual(['b']);
    expect([...lru.keys()]).toEqual(['a', 'c']);
    lru.peek('a'); // peek does not touch
    lru.set('d', 4);
    expect(evicted).toEqual(['b', 'a']);
  });
});

describe('LodSelector', () => {
  it('holds a level inside the hysteresis band and steps several levels at once', () => {
    const lod = new LodSelector({ thresholds_px: [24, 96, 384], hysteresis_percent: 10 });
    expect(lod.update(25)).toBe(1); // first frame: plain thresholds
    expect(lod.update(23)).toBe(1); // above 21.6: stays
    expect(lod.update(21.5)).toBe(0);
    expect(lod.update(25)).toBe(0); // below 26.4: stays
    expect(lod.update(500)).toBe(3); // fast zoom: three levels in one frame
    expect(lod.update(350)).toBe(3);
    expect(lod.update(345)).toBe(2);
  });
});

describe('atlas layout', () => {
  it('fits the §7.3 pixel budget and uses whole slots per layer', () => {
    const sizes = [64, 256, 1024];
    const bytes = [1, 2, 3]
      .map(
        (level) =>
          atlasLayout(level, sizes[level - 1] ?? 0).layers * ATLAS_LAYER_PX * ATLAS_LAYER_PX * 4,
      )
      .reduce((a, b) => a + b, 0);
    expect(bytes).toBeLessThanOrEqual(150 * 1024 * 1024);
    expect(atlasLayout(1, 64)).toMatchObject({ slotPx: 64, slotsPerRow: 32, slotsPerLayer: 1024 });
    expect(atlasLayout(3, 1024)).toMatchObject({ slotPx: 1024, slotsPerRow: 2, slotsPerLayer: 4 });
  });

  it('takes slot sizes from the configured variants', () => {
    expect(atlasLayout(2, 128)).toMatchObject({ slotPx: 128, slotsPerRow: 16 });
    expect(() => atlasLayout(1, 0)).toThrow(RangeError);
    expect(() => atlasLayout(3, ATLAS_LAYER_PX * 2)).toThrow(RangeError);
    expect(() => atlasLayout(4, 64)).toThrow(RangeError);
  });

  it('respects the GPU layer limit', () => {
    expect(atlasLayout(1, 64, ATLAS_LAYER_PX, 1).capacity).toBe(1024);
  });
});

describe('SlotAllocator', () => {
  it('reuses free slots first, then evicts the least recently drawn', () => {
    const slots = new SlotAllocator(2);
    expect(slots.acquire('a')).toEqual({ slot: 0, evicted: undefined });
    expect(slots.acquire('b')).toEqual({ slot: 1, evicted: undefined });
    slots.use('a');
    expect(slots.acquire('c')).toEqual({ slot: 1, evicted: 'b' });
    expect(slots.has('b')).toBe(false);
    expect(slots.use('c')).toBe(1);
    expect(slots.acquire('a')).toEqual({ slot: 0, evicted: undefined });
  });
});

describe('planImageLevels', () => {
  it('gives the nearest tiles the target level and degrades past capacity', () => {
    // capacities: L1 10, L2 4, L3 2; 90 % headroom → 9, 3, 1 usable.
    const levels = planImageLevels(16, 3, [0, 10, 4, 2]);
    expect([...levels]).toEqual([3, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0]);
  });

  it('plans nothing at L0', () => {
    expect([...planImageLevels(3, 0, [0, 10, 10, 10])]).toEqual([0, 0, 0]);
  });
});

describe('ImageLoader', () => {
  function setup(max = 2) {
    const started: string[] = [];
    const aborted: string[] = [];
    const resolvers = new Map<string, () => void>();
    const fetchFn = vi.fn((input: string, init?: RequestInit) => {
      const url = input;
      started.push(url);
      init?.signal?.addEventListener('abort', () => aborted.push(url));
      return new Promise<Response>((resolve) => {
        resolvers.set(url, () => {
          resolve(new Response(new Blob(['x'])));
        });
      });
    });
    const loaded: string[] = [];
    const cached = new Set<string>();
    const loader = new ImageLoader<string>({
      fetchFn: fetchFn as unknown as typeof fetch,
      decode: (_blob, px) => Promise.resolve(`bitmap-${px}`),
      onLoaded: (key) => {
        loaded.push(key);
        cached.add(key);
      },
      isCached: (key) => cached.has(key),
      maxConcurrent: max,
    });
    const flush = async () => {
      for (let i = 0; i < 10; i++) await Promise.resolve();
      await new Promise((r) => setTimeout(r, 0));
    };
    return { loader, started, aborted, resolvers, loaded, cached, flush };
  }

  const req = (key: string): ImageRequest => ({ key, url: `https://cdn/${key}`, px: 64 });

  it('runs at most N requests, in priority order', async () => {
    const t = setup(2);
    t.loader.setWanted([req('a'), req('b'), req('c')]);
    expect(t.started).toEqual(['https://cdn/a', 'https://cdn/b']);
    t.resolvers.get('https://cdn/a')?.();
    await t.flush();
    expect(t.loaded).toEqual(['a']);
    expect(t.started).toEqual(['https://cdn/a', 'https://cdn/b', 'https://cdn/c']);
  });

  it('cancels requests for tiles that are no longer wanted', () => {
    const t = setup(2);
    t.loader.setWanted([req('a'), req('b')]);
    t.loader.setWanted([req('b'), req('c')]);
    expect(t.aborted).toEqual(['https://cdn/a']);
    expect(t.started).toEqual(['https://cdn/a', 'https://cdn/b', 'https://cdn/c']);
  });

  it('skips images that are already cached', () => {
    const t = setup(2);
    t.cached.add('a');
    t.loader.setWanted([req('a'), req('b')]);
    expect(t.started).toEqual(['https://cdn/b']);
  });
});
