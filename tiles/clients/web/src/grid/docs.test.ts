import { describe, expect, it } from 'vitest';
import { DocError, imageObjectKey, parseChunkDoc, parseWorldDoc } from './docs';
import { FIXTURE_CDN_BASE, FixtureWorld } from './fixture';
import { WorldSource } from './world-source';

const WORLD = {
  schema: 1,
  world_version: 17,
  bounds: { min_x: -8, max_x: 7, min_y: -8, max_y: 7 },
  chunks: { '0,-1': 42, '-1,-1': 7, '0,0': 19 },
  bui_baseline: '1.0',
  published_at: '2026-12-03T10:15:22Z',
};

describe('public documents', () => {
  it('parses the docs/13 world.json example', () => {
    expect(parseWorldDoc(WORLD)).toEqual(WORLD);
  });

  it('skips malformed chunk keys and rejects unknown schemas or empty bounds', () => {
    expect(parseWorldDoc({ ...WORLD, chunks: { '0,0': 1, '+1,0': 2 } }).chunks).toEqual({
      '0,0': 1,
    });
    expect(() => parseWorldDoc({ ...WORLD, schema: 2 })).toThrow(DocError);
    expect(() =>
      parseWorldDoc({ ...WORLD, bounds: { min_x: 1, max_x: 0, min_y: 0, max_y: 0 } }),
    ).toThrow(DocError);
  });

  it('parses a chunk and validates accents', () => {
    const chunk = {
      schema: 1,
      cx: 0,
      cy: -1,
      version: 42,
      tiles: [
        {
          x: 3,
          y: -30,
          accent: '#3B82F6',
          image: '01JD8Q',
          title: "Ehsan's bakery",
          listing: '01JD8P',
          rev: 5,
        },
      ],
    };
    expect(parseChunkDoc(chunk)).toEqual({ ...chunk, taken: [] });
    const taken = [{ x: 4, y: -30 }];
    expect(parseChunkDoc({ ...chunk, taken }).taken).toEqual(taken);
    expect(() => parseChunkDoc({ ...chunk, taken: [{ x: 4 }] })).toThrow(DocError);
    expect(() =>
      parseChunkDoc({ ...chunk, tiles: [{ ...chunk.tiles[0], accent: 'red' }] }),
    ).toThrow(DocError);
  });

  it('builds image variant keys by LOD', () => {
    const sizes = [64, 256, 1024];
    expect(imageObjectKey('01JD8Q', 1, sizes)).toBe('i/01JD8Q/64.webp');
    expect(imageObjectKey('01JD8Q', 2, sizes)).toBe('i/01JD8Q/256.webp');
    expect(imageObjectKey('01JD8Q', 3, sizes)).toBe('i/01JD8Q/1024.webp');
    expect(imageObjectKey('01JD8Q', 2, [32, 128, 512])).toBe('i/01JD8Q/128.webp');
    expect(() => imageObjectKey('x', 0, sizes)).toThrow(DocError);
    expect(() => imageObjectKey('x', 4, sizes)).toThrow(DocError);
  });
});

describe('FixtureWorld', () => {
  it('publishes consistent world and chunk documents', async () => {
    const fx = new FixtureWorld(64);
    expect(fx.bounds).toEqual({ min_x: -32, max_x: 31, min_y: -32, max_y: 31 });
    const fetchFn = fx.fetch();
    const world = parseWorldDoc(await (await fetchFn(`${FIXTURE_CDN_BASE}/world.json`)).json());
    expect(Object.keys(world.chunks).sort()).toEqual(['-1,-1', '-1,0', '0,-1', '0,0']);
    const chunk = parseChunkDoc(await (await fetchFn(`${FIXTURE_CDN_BASE}/c/0_0/v1.json`)).json());
    expect(chunk.tiles.find((t) => t.x === 0 && t.y === 0)?.accent).toBe('#FFFFFF');
    expect((await fetchFn(`${FIXTURE_CDN_BASE}/c/0_0/v2.json`)).status).toBe(404);
  });
});

describe('WorldSource', () => {
  it('reads world.json from the CDN and reports only changes', async () => {
    const urls: string[] = [];
    let body = JSON.stringify(WORLD);
    const fetchFn = ((url: string) => {
      urls.push(url);
      return Promise.resolve(new Response(body));
    }) as unknown as typeof fetch;
    const seen: number[] = [];
    const src = new WorldSource({
      fetchFn,
      cdnBaseUrl: 'https://cdn.example.test',
      onWorld: (doc) => seen.push(doc.world_version),
      onError: () => undefined,
      win: null,
      doc: null,
    });
    await src.refresh();
    await src.refresh();
    body = JSON.stringify({ ...WORLD, world_version: 18 });
    await src.refresh();
    expect(urls).toEqual(Array(3).fill('https://cdn.example.test/world.json'));
    expect(seen).toEqual([17, 18]);
  });

  it('refreshes when the page regains focus', async () => {
    const listeners = new Map<string, () => void>();
    const win = {
      addEventListener: (type: string, fn: () => void) => listeners.set(type, fn),
      removeEventListener: (type: string) => listeners.delete(type),
    } as unknown as Window;
    let calls = 0;
    const fetchFn = (() => {
      calls += 1;
      return Promise.resolve(new Response(JSON.stringify(WORLD)));
    }) as unknown as typeof fetch;
    const src = new WorldSource({
      fetchFn,
      cdnBaseUrl: 'https://cdn.example.test',
      onWorld: () => undefined,
      onError: () => undefined,
      win,
      doc: null,
    });
    await src.start();
    listeners.get('focus')?.();
    await Promise.resolve();
    src.stop();
    expect(calls).toBe(2);
    expect(listeners.size).toBe(0);
  });
});
