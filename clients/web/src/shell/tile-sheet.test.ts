import { describe, expect, it, vi } from 'vitest';
import { ApiClient } from '../bui/api';
import type { Screen } from '../bui/types';
import { fixture } from '../dev/fixtures';
import {
  buiMajor,
  emptyTileSheet,
  loadTileSheet,
  mergePart,
  parseTileRoute,
  publicTileUrl,
} from './tile-sheet';

const publicTile = fixture('screen.public_tile').doc as Screen;

const part: Screen = {
  bui: '1.0',
  id: 'tile.actions',
  route: '/tile/3/-4/actions',
  presentation: 'sheet',
  refresh: { keys: ['tile:3:-4', 'wallet'] },
  toolbar: [
    {
      type: 'icon_button',
      icon: 'flag',
      label: 'Report',
      action: { type: 'navigate', route: '/report' },
    },
  ],
  body: [{ type: 'text', text: 'ignored' }],
  footer: [
    {
      type: 'button',
      label: 'Renew',
      style: 'primary',
      action: { type: 'navigate', route: '/rent/3/-4' },
    },
  ],
};

const tile = {
  x: 3,
  y: -4,
  accent: '#E8590C',
  image: '00000000-0000-7000-8000-0000000000a1',
  title: "Ehsan's bakery",
  listing: '00000000-0000-7000-8000-000000000001',
  rev: 5,
};

describe('tile sheet', () => {
  it('parses tile routes and BUI baselines', () => {
    expect(parseTileRoute('/tile/3/-4')).toEqual({ x: 3, y: -4 });
    expect(parseTileRoute('/tile/3/-4/actions')).toBeNull();
    expect(buiMajor('1.0')).toBe(1);
    expect(buiMajor('2.3')).toBe(2);
    expect(buiMajor(null)).toBe(1);
  });

  it('builds the immutable public URL from listing, rev and major', () => {
    expect(publicTileUrl('https://cdn.test', tile, 1)).toBe(
      'https://cdn.test/l/00000000-0000-7000-8000-000000000001/r5.bui-1.json',
    );
  });

  it('merges a part: toolbar appended, footer replaced, keys added, body ignored', () => {
    const merged = mergePart(publicTile, part);
    expect(merged.toolbar?.map((c) => (c as { label: string }).label)).toEqual(['Share', 'Report']);
    expect(merged.footer).toEqual(part.footer);
    expect(merged.body).toEqual(publicTile.body);
    expect(merged.refresh?.keys).toEqual(['tile:3:-4', 'wallet']);
    expect(mergePart(publicTile, { ...part, footer: [] }).footer).toEqual([]);
  });

  it('loads an occupied tile from the CDN, and the actions only when signed in', async () => {
    const urls: string[] = [];
    const fetchFn = vi.fn((url: string) => {
      urls.push(url);
      return Promise.resolve(
        new Response(JSON.stringify(url.includes('/actions') ? part : publicTile)),
      );
    }) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const deps = { api, fetchFn, cdnBaseUrl: 'https://cdn.test', major: 1 };
    const visitor = await loadTileSheet({ x: 3, y: -4, tile }, { ...deps, signedIn: false });
    expect(urls).toEqual(['https://cdn.test/l/00000000-0000-7000-8000-000000000001/r5.bui-1.json']);
    expect(visitor.footer).toBeUndefined();
    const member = await loadTileSheet({ x: 3, y: -4, tile }, { ...deps, signedIn: true });
    expect(urls).toContain('https://api.test/v1/ui/screens/tile/3/-4/actions');
    expect(member.footer).toEqual(part.footer);
  });

  it('loads an empty tile as a native body plus the actions part', async () => {
    const fetchFn = vi.fn(() =>
      Promise.resolve(new Response(JSON.stringify(part))),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 1, y: 2, tile: null },
      { api, fetchFn, cdnBaseUrl: 'https://cdn.test', major: 1, signedIn: false },
    );
    expect(sheet.body).toEqual(emptyTileSheet(1, 2).body);
    expect(sheet.footer).toEqual(part.footer);
  });

  it('still shows an empty tile when the actions part fails', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const fetchFn = vi.fn(() =>
      Promise.reject(new TypeError('offline')),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 1, y: 2, tile: null },
      { api, fetchFn, cdnBaseUrl: 'https://cdn.test', major: 1, signedIn: true },
    );
    expect(sheet.title).toBe('Tile 1, 2');
    vi.restoreAllMocks();
  });
});
