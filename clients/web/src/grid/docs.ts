/**
 * Public bucket documents read by the wall (docs/13-published-content.md §3): `world.json` and chunk
 * documents `c/{cx}_{cy}/v{n}.json`.
 *
 * TODO(contracts): switch to the generated types in `src/gen/public/` once
 * `contracts/public/*.schema.json` lands (`pnpm gen` already picks them up). Until then these are
 * written by hand from docs/13 §3. The parsers below stay either way: bucket content is untrusted
 * input and is validated before it reaches the renderer.
 */
import type { Bounds } from './math';
import { parseChunkKey } from './math';

/** Document schema version this client understands. */
export const PUBLIC_DOC_SCHEMA = 1;

export interface WorldDoc {
  readonly schema: number;
  readonly world_version: number;
  readonly bounds: Bounds;
  /** Version of every non-empty chunk, keyed `"cx,cy"`. */
  readonly chunks: Readonly<Record<string, number>>;
  readonly bui_baseline: string;
  readonly published_at: string;
}

export interface ChunkTile {
  readonly x: number;
  readonly y: number;
  /** `#RRGGBB`. */
  readonly accent: string;
  /** Tile image id (`i/{image}/{64,256,1024}.webp`), or `null` while none is published. */
  readonly image: string | null;
  readonly title: string;
  readonly listing: string;
  readonly rev: number;
}

export interface ChunkDoc {
  readonly schema: number;
  readonly cx: number;
  readonly cy: number;
  readonly version: number;
  readonly tiles: readonly ChunkTile[];
}

export class DocError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'DocError';
  }
}

type Obj = Record<string, unknown>;

function obj(v: unknown, what: string): Obj {
  if (typeof v !== 'object' || v === null || Array.isArray(v)) {
    throw new DocError(`${what} must be an object.`);
  }
  return v as Obj;
}

function int(v: unknown, what: string): number {
  if (typeof v !== 'number' || !Number.isSafeInteger(v)) {
    throw new DocError(`${what} must be an integer.`);
  }
  return v;
}

function str(v: unknown, what: string): string {
  if (typeof v !== 'string') throw new DocError(`${what} must be a string.`);
  return v;
}

function schema(o: Obj, what: string): number {
  const s = int(o.schema, `${what}.schema`);
  if (s !== PUBLIC_DOC_SCHEMA) throw new DocError(`${what}: unsupported schema ${s}.`);
  return s;
}

export function parseWorldDoc(json: unknown): WorldDoc {
  const o = obj(json, 'world.json');
  const b = obj(o.bounds, 'world.json bounds');
  const bounds: Bounds = {
    min_x: int(b.min_x, 'bounds.min_x'),
    max_x: int(b.max_x, 'bounds.max_x'),
    min_y: int(b.min_y, 'bounds.min_y'),
    max_y: int(b.max_y, 'bounds.max_y'),
  };
  if (bounds.max_x < bounds.min_x || bounds.max_y < bounds.min_y) {
    throw new DocError('world.json bounds are empty.');
  }
  const chunksIn = obj(o.chunks, 'world.json chunks');
  const chunks: Record<string, number> = {};
  for (const [key, version] of Object.entries(chunksIn)) {
    // Unknown or malformed keys are skipped rather than failing the whole wall.
    if (parseChunkKey(key) === null) continue;
    chunks[key] = int(version, `chunks["${key}"]`);
  }
  return {
    schema: schema(o, 'world.json'),
    world_version: int(o.world_version, 'world_version'),
    bounds,
    chunks,
    bui_baseline: typeof o.bui_baseline === 'string' ? o.bui_baseline : '',
    published_at: typeof o.published_at === 'string' ? o.published_at : '',
  };
}

const ACCENT_RE = /^#[0-9a-fA-F]{6}$/;

export function parseChunkDoc(json: unknown): ChunkDoc {
  const o = obj(json, 'chunk');
  const tilesIn = o.tiles;
  if (!Array.isArray(tilesIn)) throw new DocError('chunk tiles must be an array.');
  const tiles: ChunkTile[] = [];
  for (const t of tilesIn) {
    const tile = obj(t, 'chunk tile');
    const accent = str(tile.accent, 'tile.accent');
    if (!ACCENT_RE.test(accent)) throw new DocError(`tile.accent ${accent} is not #RRGGBB.`);
    tiles.push({
      x: int(tile.x, 'tile.x'),
      y: int(tile.y, 'tile.y'),
      accent,
      image: tile.image === null || tile.image === undefined ? null : str(tile.image, 'tile.image'),
      title: typeof tile.title === 'string' ? tile.title : '',
      listing: typeof tile.listing === 'string' ? tile.listing : '',
      rev: typeof tile.rev === 'number' ? tile.rev : 0,
    });
  }
  return {
    schema: schema(o, 'chunk'),
    cx: int(o.cx, 'chunk.cx'),
    cy: int(o.cy, 'chunk.cy'),
    version: int(o.version, 'chunk.version'),
    tiles,
  };
}

/** Image variant sizes in px, by LOD level 1..3 (docs/08-media-pipeline.md). Index 0 is unused. */
export const IMAGE_VARIANT_PX = [0, 64, 256, 1024] as const;

/** Bucket key of an image variant for LOD `level` (1..3). */
export function imageObjectKey(imageId: string, level: number): string {
  const px = IMAGE_VARIANT_PX[level];
  if (px === undefined || px === 0) throw new DocError(`No image variant for LOD ${level}.`);
  return `i/${encodeURIComponent(imageId)}/${px}.webp`;
}
