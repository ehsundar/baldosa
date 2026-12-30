import { describe, expect, it, vi } from 'vitest';
import { ApiClient } from '../api';
import type { Screen } from '@ehsandar/bui';
import { fixture } from '../dev/fixtures';
import {
  besideSheet,
  withShare,
  withUntil,
  buiMajor,
  emptyTileSheet,
  fallbackTileSheet,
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

  it('merges a part: toolbar appended, footer replaced, keys and body added', () => {
    const merged = mergePart(publicTile, part);
    expect(merged.toolbar?.map((c) => (c as { label: string }).label)).toEqual(['Share', 'Report']);
    expect(merged.footer).toEqual(part.footer);
    expect(merged.body).toEqual(publicTile.body);
    expect(merged.refresh?.keys).toEqual(['tile:3:-4', 'wallet']);
    expect(mergePart(publicTile, { ...part, footer: [] }).footer).toEqual([]);
    const own: Screen = { ...part, body: [{ type: 'text', text: 'Yours' }] };
    expect(mergePart(publicTile, own).body).toEqual([
      ...(publicTile.body ?? []),
      ...(own.body ?? []),
    ]);
  });

  it("replaces the body on one's own tile, and leaves Edit to the footer", () => {
    const edit = {
      type: 'button',
      label: 'Edit ad',
      action: { type: 'navigate', route: '/content/documents/d1/edit' },
    } as const;
    const own: Screen = { ...part, id: 'own_tile', body: [{ type: 'text', text: 'Yours' }] };
    const merged = mergePart(
      { ...publicTile, toolbar: [...(publicTile.toolbar ?? []), edit] },
      own,
    );
    expect(merged.body).toEqual(own.body);
    expect(merged.toolbar).toEqual(mergePart(publicTile, own).toolbar);
  });

  it("loads an occupied tile's ad from the CMS, and the actions only when signed in", async () => {
    const adView: Screen = {
      bui: '1.0',
      id: 'content_document',
      route: '/content/documents/00000000-0000-7000-8000-000000000001',
      presentation: 'push',
      title: "Ehsan's bakery",
      refresh: { keys: ['content:00000000-0000-7000-8000-000000000001'] },
      toolbar: [
        {
          type: 'icon_button',
          icon: 'edit',
          label: 'Edit ad',
          action: { type: 'navigate', route: '/content/documents/x/edit' },
        },
      ],
      body: [{ type: 'text', text: 'Sourdough every Saturday.' }],
    };
    const owner: Screen = { ...part, toolbar: adView.toolbar };
    const urls: string[] = [];
    const fetchFn = vi.fn((url: string) => {
      urls.push(url);
      const doc = url.includes('/actions')
        ? owner
        : url.includes('/content/')
          ? adView
          : publicTile;
      return Promise.resolve(new Response(JSON.stringify(doc)));
    }) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const deps = {
      api,
      fetchFn,
      cdnBaseUrl: 'https://cdn.test',
      major: 1,
      imagePx: 1024,
      shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
    };
    const visitor = await loadTileSheet({ x: 3, y: -4, tile }, { ...deps, signedIn: false });
    expect(urls).toEqual([
      'https://api.test/v1/ui/screens/content/documents/00000000-0000-7000-8000-000000000001',
      // How long it is lit.
      'https://cdn.test/l/00000000-0000-7000-8000-000000000001/r5.json',
    ]);
    expect(visitor).toMatchObject({ id: 'tile', route: '/tile/3/-4', presentation: 'sheet' });
    expect(visitor.body).toEqual(adView.body);
    expect(visitor.refresh?.keys).toEqual([
      'tile:3:-4',
      'listing:00000000-0000-7000-8000-000000000001',
      'content:00000000-0000-7000-8000-000000000001',
    ]);
    expect(visitor.footer).toBeUndefined();
    const member = await loadTileSheet({ x: 3, y: -4, tile }, { ...deps, signedIn: true });
    expect(urls).toContain('https://api.test/v1/ui/screens/tile/3/-4/actions');
    expect(member.footer).toEqual(part.footer);
    // The owner's "Edit ad" is the CMS's; Baldosa's copy of it is dropped.
    expect(member.toolbar?.map((c) => (c as { label?: string }).label)).toEqual([
      'Share',
      'Edit ad',
    ]);
  });

  it('shows the published sheet from the CDN when the CMS cannot answer', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const fetchFn = vi.fn((url: string) =>
      Promise.resolve(
        url.includes('/content/')
          ? new Response('', { status: 502 })
          : new Response(JSON.stringify(publicTile)),
      ),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 3, y: -4, tile },
      {
        api,
        fetchFn,
        cdnBaseUrl: 'https://cdn.test',
        major: 1,
        signedIn: false,
        imagePx: 1024,
        shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
      },
    );
    expect(sheet.body).toEqual(publicTile.body);
    vi.restoreAllMocks();
  });

  it('loads an empty tile as a native body plus the actions part', async () => {
    const free: Screen = { ...part, body: [] };
    const fetchFn = vi.fn(() =>
      Promise.resolve(new Response(JSON.stringify(free))),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 1, y: 2, tile: null },
      {
        api,
        fetchFn,
        cdnBaseUrl: 'https://cdn.test',
        major: 1,
        signedIn: false,
        imagePx: 1024,
        shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
      },
    );
    expect(sheet.body).toEqual(emptyTileSheet(1, 2).body);
    expect(sheet.footer).toEqual(part.footer);
  });

  it('says whose an empty tile is when the actions part has a body', async () => {
    const taken: Screen = { ...part, body: [{ type: 'empty_state', title: 'This tile is taken' }] };
    const fetchFn = vi.fn(() =>
      Promise.resolve(new Response(JSON.stringify(taken))),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 1, y: 2, tile: null },
      {
        api,
        fetchFn,
        cdnBaseUrl: 'https://cdn.test',
        major: 1,
        signedIn: false,
        imagePx: 1024,
        shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
      },
    );
    expect(sheet.body).toEqual(taken.body);
    expect(sheet.title).toBe('Tile 1, 2');
  });

  it('still shows an empty tile when the actions part fails', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const fetchFn = vi.fn(() =>
      Promise.reject(new TypeError('offline')),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const sheet = await loadTileSheet(
      { x: 1, y: 2, tile: null },
      {
        api,
        fetchFn,
        cdnBaseUrl: 'https://cdn.test',
        major: 1,
        signedIn: true,
        imagePx: 1024,
        shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
      },
    );
    expect(sheet.title).toBe('Tile 1, 2');
    // One the wall draws as taken is not called free.
    const taken = await loadTileSheet(
      { x: 1, y: 2, tile: null, taken: true },
      {
        api,
        fetchFn,
        cdnBaseUrl: 'https://cdn.test',
        major: 1,
        signedIn: true,
        imagePx: 1024,
        shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
      },
    );
    expect(taken.body).toEqual([
      { type: 'empty_state', icon: 'lock', title: 'This tile is taken' },
    ]);
    vi.restoreAllMocks();
  });

  it('falls back to a native sheet from the chunk tile when the published sheet is missing', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const fetchFn = vi.fn((url: string) =>
      Promise.resolve(
        url.includes('/actions')
          ? new Response(JSON.stringify(part))
          : new Response('<Error>NoSuchKey</Error>', { status: 404 }),
      ),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    const deps = {
      api,
      fetchFn,
      cdnBaseUrl: 'https://cdn.test',
      major: 1,
      imagePx: 1024,
      shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
    };
    const sheet = await loadTileSheet({ x: 3, y: -4, tile }, { ...deps, signedIn: true });
    expect(sheet.title).toBe("Ehsan's bakery");
    expect(sheet.body).toEqual(fallbackTileSheet(3, -4, tile, 'https://cdn.test', 1024).body);
    expect(sheet.body?.[0]).toMatchObject({
      type: 'image',
      url: 'https://cdn.test/i/00000000-0000-7000-8000-0000000000a1/1024.webp',
      placeholder: '#E8590C',
    });
    expect(sheet.footer).toEqual(part.footer);
    expect(sheet.refresh?.keys).toContain('listing:00000000-0000-7000-8000-000000000001');
    vi.restoreAllMocks();
  });

  it('still fails on other CDN errors', async () => {
    const fetchFn = vi.fn(() =>
      Promise.resolve(new Response('', { status: 503 })),
    ) as unknown as typeof fetch;
    const api = new ApiClient({ apiBaseUrl: 'https://api.test', fetchFn, islands: [] });
    await expect(
      loadTileSheet(
        { x: 3, y: -4, tile },
        {
          api,
          fetchFn,
          cdnBaseUrl: 'https://cdn.test',
          major: 1,
          signedIn: false,
          imagePx: 1024,
          shareUrl: 'https://baldosa.test/tiles/tile/3/-4',
        },
      ),
    ).rejects.toThrow('503');
  });

  it('says how long it is lit, can be shared, and offers the tile beside it', () => {
    const sheet = {
      ...publicTile,
      title: 'Boat',
      toolbar: [],
      body: [
        {
          type: 'section',
          children: [
            {
              type: 'row',
              title: 'Leila Haddad',
              subtitle: 'Owner',
              leading: { type: 'avatar', name: 'Leila Haddad' },
            },
          ],
        },
      ],
    } as Screen;
    const until = withUntil(sheet, new Date('2027-04-02T10:00:00Z'));
    expect(JSON.stringify(until.body)).toContain('Up until 2 April');
    expect(withUntil(sheet, null)).toBe(sheet);
    const shared = withShare(sheet, 'https://baldosa.test/tiles/tile/3/-4');
    expect(shared.toolbar).toMatchObject([{ type: 'icon_button', action: { type: 'share' } }]);
    expect(withShare(shared, 'https://baldosa.test/').toolbar).toHaveLength(1);
    expect(JSON.stringify(besideSheet(sheet, { x: 4, y: -4 }).body)).toContain('beside Leila');
  });
});
