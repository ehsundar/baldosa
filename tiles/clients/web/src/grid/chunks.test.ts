import { describe, expect, it, vi } from 'vitest';
import { ChunkStore, type ChunkEntry } from './chunks';
import type { WorldDoc } from './docs';
import { buildChunkInstances, readInstance } from './instances';

const CDN = 'https://cdn.example.test';

function world(chunks: Record<string, number>): WorldDoc {
  return {
    schema: 1,
    world_version: 1,
    bounds: { min_x: -40, max_x: 39, min_y: -40, max_y: 39 },
    chunks,
    bui_baseline: '1.0',
    published_at: '2026-11-30T00:00:00Z',
  };
}

function chunkJson(cx: number, cy: number, version: number) {
  return {
    schema: 1,
    cx,
    cy,
    version,
    tiles: [
      {
        x: cx * 32 + 3,
        y: cy * 32 + 2,
        accent: '#3B82F6',
        image: `img-${version}`,
        title: 't',
        listing: 'l',
        rev: 1,
      },
    ],
    // The second one is of another chunk.
    taken: [
      { x: cx * 32 + 4, y: cy * 32 + 2 },
      { x: cx * 32 + 32, y: cy * 32 },
    ],
  };
}

/** A mock fetch serving chunk documents; resolves only when `release()` is called. */
function mockFetch(opts: { fail?: Set<string> } = {}) {
  const calls: string[] = [];
  const waiting: (() => void)[] = [];
  const fetchFn = vi.fn((input: string) => {
    const url = input;
    calls.push(url);
    const m = /\/c\/(-?\d+)_(-?\d+)\/v(\d+)\.json$/.exec(url);
    return new Promise<Response>((resolve) => {
      waiting.push(() => {
        if (!m || opts.fail?.has(url)) {
          resolve(new Response('nope', { status: 404 }));
          return;
        }
        resolve(new Response(JSON.stringify(chunkJson(Number(m[1]), Number(m[2]), Number(m[3])))));
      });
    });
  });
  const release = async () => {
    while (waiting.length > 0) waiting.shift()?.();
    // Let the store's promise chains run.
    for (let i = 0; i < 10; i++) await Promise.resolve();
    await new Promise((r) => setTimeout(r, 0));
  };
  return { fetchFn: fetchFn as unknown as typeof fetch, calls, release };
}

describe('ChunkStore', () => {
  it('knows the taken tiles without a picture, and draws them', async () => {
    const { fetchFn, release } = mockFetch();
    const loaded: ChunkEntry[] = [];
    const store = new ChunkStore({
      fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      onLoaded: (e) => loaded.push(e),
    });
    store.setWorld(world({ '-1,0': 1 }));
    store.request(['-1,0']);
    await release();
    expect(store.isTaken(-28, 2)).toBe(true);
    expect(store.tileAt(-28, 2)).toBeUndefined();
    expect(store.isTaken(-29, 2)).toBe(false); // has a picture
    expect(store.isTaken(-27, 2)).toBe(false); // free
    expect(store.isTaken(0, 0)).toBe(false); // listed in the wrong chunk
    const entry = loaded[0];
    if (!entry) throw new Error('not loaded');
    const { data, count } = buildChunkInstances(entry.byLocal, entry.taken, '#010203', 32);
    expect(count).toBe(2);
    expect(readInstance(new DataView(data), 1)).toEqual({ x: 4, y: 2, rgba: [1, 2, 3, 255] });
  });

  it('fetches only published chunks, by versioned key, from the CDN', async () => {
    const m = mockFetch();
    const loaded: ChunkEntry[] = [];
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      onLoaded: (e) => loaded.push(e),
    });
    store.setWorld(world({ '0,-1': 42, '-1,-1': 7 }));
    store.request(['0,-1', '5,5', '-1,-1', '0,-1']);
    expect(m.calls).toEqual([`${CDN}/c/0_-1/v42.json`, `${CDN}/c/-1_-1/v7.json`]);
    await m.release();
    expect(loaded.map((e) => e.key)).toEqual(['0,-1', '-1,-1']);
    expect(store.tileAt(3, -30)?.image).toBe('img-42');
    expect(store.tileAt(4, -30)).toBeUndefined();
    // Cached at the right version: no refetch.
    store.request(['0,-1']);
    expect(m.calls).toHaveLength(2);
  });

  it('keeps an old version drawable until the new one arrives, then swaps', async () => {
    const m = mockFetch();
    const store = new ChunkStore({ fetchFn: m.fetchFn, cdnBaseUrl: CDN, chunkSize: 32 });
    store.setWorld(world({ '0,0': 1 }));
    store.request(['0,0']);
    await m.release();
    store.setWorld(world({ '0,0': 2 }));
    store.request(['0,0']);
    expect(store.get('0,0')?.doc.version).toBe(1);
    await m.release();
    expect(store.get('0,0')?.doc.version).toBe(2);
    expect(m.calls.at(-1)).toBe(`${CDN}/c/0_0/v2.json`);
  });

  it('isCurrent: false while a newer published version loads (ActionResult.published)', async () => {
    const m = mockFetch();
    const store = new ChunkStore({ fetchFn: m.fetchFn, cdnBaseUrl: CDN, chunkSize: 32 });
    expect(store.isCurrent('0,0')).toBe(false);
    store.setWorld(world({ '0,0': 1 }));
    store.request(['0,0']);
    await m.release();
    expect(store.isCurrent('0,0')).toBe(true);
    store.setWorld(world({ '0,0': 2 }));
    expect(store.isCurrent('0,0')).toBe(false);
    store.request(['0,0']);
    await m.release();
    expect(store.isCurrent('0,0')).toBe(true);
  });

  it('drops chunks that became empty and reports the eviction', async () => {
    const m = mockFetch();
    const evicted: string[] = [];
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      onEvict: (e) => evicted.push(e.key),
    });
    store.setWorld(world({ '0,0': 1 }));
    store.request(['0,0']);
    await m.release();
    store.setWorld(world({}));
    expect(store.get('0,0')).toBeUndefined();
    expect(evicted).toEqual(['0,0']);
  });

  it('evicts least recently used chunks beyond its capacity', async () => {
    const m = mockFetch();
    const evicted: string[] = [];
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      capacity: 2,
      onEvict: (e) => evicted.push(e.key),
    });
    store.setWorld(world({ '0,0': 1, '1,0': 1, '2,0': 1 }));
    store.request(['0,0', '1,0']);
    await m.release();
    store.get('0,0'); // touch: 1,0 is now the oldest
    store.request(['2,0']);
    await m.release();
    expect(evicted).toEqual(['1,0']);
    expect(store.cachedCount).toBe(2);
  });

  it('bounds concurrency and replaces the queue with the latest request', async () => {
    const m = mockFetch();
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      maxConcurrent: 2,
    });
    store.setWorld(world({ '0,0': 1, '1,0': 1, '2,0': 1, '3,0': 1 }));
    store.request(['0,0', '1,0', '2,0']);
    expect(m.calls).toHaveLength(2);
    store.request(['3,0']); // 2,0 is no longer wanted
    await m.release();
    await m.release();
    expect(m.calls.map((u) => u.slice(CDN.length))).toEqual([
      '/c/0_0/v1.json',
      '/c/1_0/v1.json',
      '/c/3_0/v1.json',
    ]);
  });

  it('backs off after a failure and retries later', async () => {
    let now = 0;
    const m = mockFetch({ fail: new Set([`${CDN}/c/0_0/v1.json`]) });
    const errors: string[] = [];
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      firstRetryMs: 1000,
      now: () => now,
      onError: (key) => errors.push(key),
    });
    store.setWorld(world({ '0,0': 1 }));
    store.request(['0,0']);
    await m.release();
    expect(errors).toEqual(['0,0']);
    store.request(['0,0']);
    expect(m.calls).toHaveLength(1);
    now = 1500;
    store.request(['0,0']);
    expect(m.calls).toHaveLength(2);
  });

  it('retries soon at first, then less and less often, and at once for a newer version', async () => {
    let now = 0;
    const m = mockFetch({ fail: new Set([`${CDN}/c/0_0/v2.json`]) });
    const waits: number[] = [];
    const store = new ChunkStore({
      fetchFn: m.fetchFn,
      cdnBaseUrl: CDN,
      chunkSize: 32,
      firstRetryMs: 250,
      retryMs: 1000,
      now: () => now,
      onError: (_key, _err, retryInMs) => waits.push(retryInMs),
    });
    store.setWorld(world({ '0,0': 2 }));
    for (let i = 0; i < 4; i++) {
      store.request(['0,0']);
      await m.release();
      now += 1000;
      // `world.json` is read again meanwhile, with nothing new: the back-off goes on.
      store.setWorld(world({ '0,0': 2 }));
    }
    expect(waits).toEqual([250, 500, 1000, 1000]);
    now -= 999;
    store.request(['0,0']);
    expect(m.calls).toHaveLength(4);
    store.setWorld(world({ '0,0': 3 }));
    store.request(['0,0']);
    expect(m.calls).toHaveLength(5);
  });
});
