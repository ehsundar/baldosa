/**
 * A synthetic world served through a fake `fetch`, for development and benchmarks without a server
 * (`?fixture=N` → an N × N world centred on the origin). It answers exactly the requests the client
 * makes in production — `/v1/config`, `world.json`, chunk documents, image variants and the pre-built
 * public tile sheets (`l/{listing}/r{rev}.bui-1.json`) — so the whole read path is exercised. The API
 * side is a visitor's: `/v1/auth/session` answers 401 and an empty tile's actions part offers sign-in.
 * Deterministic: the same N always yields the same world.
 */
import type { Screen } from '@ehsandar/bui';
import type { ClientConfig } from '../config';
import type { ChunkDoc, ChunkTile, WorldDoc } from './docs';
import { chunkKey, chunkOf, type Bounds } from './math';

export const FIXTURE_API_BASE = 'https://fixture.invalid/api';
export const FIXTURE_CDN_BASE = 'https://fixture.invalid/cdn';
/** Largest accepted `?fixture=N`. */
export const FIXTURE_MAX_SIZE = 1024;
/** Share of fixture tiles that are rented. */
export const FIXTURE_OCCUPANCY = 0.8;

/** The documented `/v1/config` defaults (tiles/docs/api.md §2.1). */
export const FIXTURE_CONFIG: ClientConfig = {
  bui_version: '1.0',
  cdn_base_url: FIXTURE_CDN_BASE,
  min_client_versions: { web: '0.0.0', ios: '0.0.0' },
  features: { dev_auth: false },
  grid: {
    chunk_size: 32,
    lod_thresholds_px: [24, 96, 384],
    lod_hysteresis_percent: 10,
    zoom_out_floor_dp: 4,
    zoom_in_max_viewport_percent: 90,
  },
  limits: {
    images: {
      accepted_content_types: ['image/jpeg', 'image/png', 'image/webp'],
      max_original_bytes: 26214400,
      max_original_side_px: 12000,
      max_original_megapixels: 60,
      min_crop_px: 256,
      variant_sizes_px: [64, 256, 1024],
      per_listing: 10,
    },
    text: {
      title_min: 1,
      title_max: 80,
      description_max: 2000,
      link_url_max: 500,
      contact_max: 200,
      name_max: 60,
      hidden_reason_max: 300,
      listings_per_user: 100,
      report_reason_max: 1000,
    },
    rentals: {
      active_per_user: 50,
      max_days: 365,
      max_paid_ahead_days: 60,
      expiry_reminder_secs: 86_400,
      reminders_per_pass: 200,
      warn_days: 3,
      pause_max_days: 60,
      move_steps: 10,
    },
  },
};

/** Deterministic hash of two integers to [0, 1). */
function hash01(x: number, y: number, salt: number): number {
  let h = Math.imul(x, 0x27d4eb2d) ^ Math.imul(y, 0x165667b1) ^ Math.imul(salt, 0x9e3779b1);
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  h ^= h >>> 16;
  return (h >>> 0) / 4294967296;
}

function hslHex(h: number, s: number, l: number): string {
  const a = s * Math.min(l, 1 - l);
  const f = (n: number): string => {
    const k = (n + h * 12) % 12;
    const v = l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(v * 255)
      .toString(16)
      .padStart(2, '0');
  };
  return `#${f(0)}${f(8)}${f(4)}`.toUpperCase();
}

export class FixtureWorld {
  readonly bounds: Bounds;
  readonly chunkSize: number;
  private readonly chunks = new Map<string, ChunkDoc>();

  constructor(
    readonly size: number,
    chunkSize = FIXTURE_CONFIG.grid.chunk_size,
  ) {
    const n = Math.max(1, Math.min(FIXTURE_MAX_SIZE, Math.floor(size)));
    const min = -Math.floor(n / 2);
    this.bounds = { min_x: min, max_x: min + n - 1, min_y: min, max_y: min + n - 1 };
    this.chunkSize = chunkSize;
    const tilesByChunk = new Map<string, { cx: number; cy: number; tiles: ChunkTile[] }>();
    for (let y = this.bounds.min_y; y <= this.bounds.max_y; y++) {
      for (let x = this.bounds.min_x; x <= this.bounds.max_x; x++) {
        const tile = this.tile(x, y);
        if (!tile) continue;
        const c = chunkOf(x, y, chunkSize);
        let bucket = tilesByChunk.get(c.key);
        if (!bucket) {
          bucket = { cx: c.cx, cy: c.cy, tiles: [] };
          tilesByChunk.set(c.key, bucket);
        }
        bucket.tiles.push(tile);
      }
    }
    for (const [key, { cx, cy, tiles }] of tilesByChunk) {
      this.chunks.set(key, { schema: 1, cx, cy, version: 1, tiles, taken: [] });
    }
  }

  /** The rented tile at `(x, y)`, or `undefined` for an empty one. Origin is always rented. */
  tile(x: number, y: number): ChunkTile | undefined {
    if (!(x === 0 && y === 0) && hash01(x, y, 1) >= FIXTURE_OCCUPANCY) return undefined;
    const accent = x === 0 && y === 0 ? '#FFFFFF' : this.accent(x, y);
    return {
      x,
      y,
      accent,
      image: `fx_${x}_${y}`,
      title: `Fixture tile ${x}, ${y}`,
      listing: `fx-listing-${x}-${y}`,
      rev: 1,
    };
  }

  accent(x: number, y: number): string {
    const w = this.bounds.max_x - this.bounds.min_x + 1;
    const hue = (x - this.bounds.min_x) / w;
    return hslHex(hue, 0.6, 0.35 + hash01(x, y, 2) * 0.3);
  }

  world(): WorldDoc {
    const chunks: Record<string, number> = {};
    for (const [key, doc] of this.chunks) chunks[key] = doc.version;
    return {
      schema: 1,
      world_version: 1,
      bounds: this.bounds,
      chunks,
      bui_baseline: '1.0',
      published_at: '2026-11-30T00:00:00Z',
    };
  }

  chunk(cx: number, cy: number): ChunkDoc | undefined {
    return this.chunks.get(chunkKey(cx, cy));
  }

  /** A fake `fetch` serving this world. Images are drawn on demand (needs `OffscreenCanvas`). */
  fetch(): typeof fetch {
    const json = (body: unknown): Response =>
      new Response(JSON.stringify(body), { headers: { 'Content-Type': 'application/json' } });
    const notFound = (): Response => new Response('Not found', { status: 404 });
    return async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
      const url = typeof input === 'string' ? input : input instanceof URL ? input.href : input.url;
      if (init?.signal?.aborted) throw new DOMException('Aborted', 'AbortError');
      if (url === `${FIXTURE_API_BASE}/v1/config`) return json(FIXTURE_CONFIG);
      if (url === `${FIXTURE_API_BASE}/v1/auth/session`) {
        return new Response(JSON.stringify({ error: { code: 'unauthenticated' } }), {
          status: 401,
        });
      }
      const actions = /\/v1\/ui\/screens\/tile\/(-?\d+)\/(-?\d+)\/actions$/.exec(url);
      if (actions && url.startsWith(`${FIXTURE_API_BASE}/`)) {
        return json(this.tileActions(Number(actions[1]), Number(actions[2])));
      }
      if (!url.startsWith(`${FIXTURE_CDN_BASE}/`)) return notFound();
      const key = url.slice(FIXTURE_CDN_BASE.length + 1);
      if (key === 'world.json') return json(this.world());
      const chunk = /^c\/(-?\d+)_(-?\d+)\/v(\d+)\.json$/.exec(key);
      if (chunk) {
        const doc = this.chunk(Number(chunk[1]), Number(chunk[2]));
        return doc?.version === Number(chunk[3]) ? json(doc) : notFound();
      }
      const sheet = /^l\/fx-listing-(-?\d+)-(-?\d+)\/r1\.bui-1\.json$/.exec(key);
      if (sheet) {
        const doc = this.tileSheet(Number(sheet[1]), Number(sheet[2]));
        return doc ? json(doc) : notFound();
      }
      const image = /^i\/fx_(-?\d+)_(-?\d+)\/(\d+)\.webp$/.exec(key);
      if (image) {
        const px = Number(image[3]);
        if (!FIXTURE_CONFIG.limits.images.variant_sizes_px.includes(px)) return notFound();
        const blob = await this.drawImage(Number(image[1]), Number(image[2]), px);
        return new Response(blob, { headers: { 'Content-Type': blob.type } });
      }
      return notFound();
    };
  }

  /** The pre-built public tile sheet, shaped like the publisher's (core components only). */
  tileSheet(x: number, y: number): Screen | undefined {
    const tile = this.tile(x, y);
    if (!tile) return undefined;
    return {
      bui: '1.0',
      id: 'tile',
      route: `/tile/${x}/${y}`,
      presentation: 'sheet',
      title: tile.title,
      detents: ['medium', 'large'],
      refresh: { keys: [`tile:${x}:${y}`] },
      toolbar: [
        {
          type: 'icon_button',
          icon: 'share',
          label: 'Share',
          action: {
            type: 'share',
            url: `https://baldosa.app/tiles/@${x},${y}`,
            text: tile.title,
          },
        },
      ],
      body: [
        {
          type: 'image',
          url: `${FIXTURE_CDN_BASE}/i/${tile.image}/1024.webp`,
          alt: tile.title,
          aspect: 'square',
          placeholder: tile.accent,
        },
        { type: 'text', text: tile.title, style: 'title' },
        { type: 'text', text: 'A synthetic tile from the fixture world.', tone: 'secondary' },
        {
          type: 'section',
          children: [
            {
              type: 'row',
              title: 'Fixture owner',
              subtitle: 'Owner',
              leading: { type: 'avatar', name: 'Fixture owner' },
            },
          ],
        },
      ],
    };
  }

  /** A visitor's actions part for a tile: empty tiles offer "Buy this tile" behind sign-in. */
  tileActions(x: number, y: number): Screen {
    const rent = { type: 'navigate' as const, route: `/rent/${x}/${y}` };
    return {
      bui: '1.0',
      id: 'tile.actions',
      route: `/tile/${x}/${y}/actions`,
      presentation: 'sheet',
      refresh: { keys: [`tile:${x}:${y}`] },
      footer: this.tile(x, y)
        ? []
        : [
            {
              type: 'button',
              label: 'Buy this tile',
              style: 'primary',
              action: { type: 'sign_in', then: rent },
            },
          ],
    };
  }

  /** A square picture for a tile: accent background, a lighter diagonal and the coordinates. */
  async drawImage(x: number, y: number, px: number): Promise<Blob> {
    const canvas = new OffscreenCanvas(px, px);
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('No 2D context for fixture images.');
    const accent = this.tile(x, y)?.accent ?? '#808080';
    ctx.fillStyle = accent;
    ctx.fillRect(0, 0, px, px);
    const g = ctx.createLinearGradient(0, 0, px, px);
    g.addColorStop(0, 'rgba(255,255,255,0.35)');
    g.addColorStop(1, 'rgba(0,0,0,0.35)');
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, px, px);
    ctx.strokeStyle = 'rgba(255,255,255,0.5)';
    ctx.lineWidth = Math.max(1, px / 32);
    ctx.beginPath();
    ctx.arc(px / 2, px / 2, px * 0.3, 0, Math.PI * 2);
    ctx.stroke();
    ctx.fillStyle = '#ffffff';
    ctx.font = `600 ${Math.round(px / 5)}px system-ui, sans-serif`;
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    ctx.fillText(`${x},${y}`, px / 2, px / 2);
    return canvas.convertToBlob({ type: 'image/webp', quality: 0.8 });
  }
}
