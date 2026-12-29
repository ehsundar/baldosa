/**
 * Public bucket documents read by the wall (tiles/docs/published-content.md §3): `world.json` and chunk
 * documents `c/{cx}_{cy}/v{n}.json`.
 *
 * Shapes come from the generated types in `src/gen/public/` (from `contracts/public/*.schema.json`).
 * The parsers below stay: bucket content is untrusted input and is validated before it reaches the
 * renderer.
 */
import type { ChunkDocument, ChunkTile as GeneratedChunkTile } from '../gen/public/chunk';
import type { WorldDocument } from '../gen/public/world';
import type { Bounds } from './math';
import { parseChunkKey } from './math';

/** Document schema version this client understands. */
export const PUBLIC_DOC_SCHEMA = 1;

/** A parsed `world.json`: chunk keys are validated, so every listed key has a version. */
export type WorldDoc = Readonly<Omit<WorldDocument, 'chunks'>> & {
  /** Version of every non-empty chunk, keyed `"cx,cy"`. */
  readonly chunks: Readonly<Record<string, number>>;
};

export type ChunkTile = Readonly<GeneratedChunkTile>;

export type ChunkDoc = Readonly<Omit<ChunkDocument, 'tiles' | 'taken'>> & {
  readonly tiles: readonly ChunkTile[];
  /** Tiles that show nothing and are not free (the document leaves out an empty list). */
  readonly taken: readonly { readonly x: number; readonly y: number }[];
};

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
      image: str(tile.image, 'tile.image'),
      title: typeof tile.title === 'string' ? tile.title : '',
      listing: typeof tile.listing === 'string' ? tile.listing : '',
      rev: typeof tile.rev === 'number' ? tile.rev : 0,
    });
  }
  const takenIn = o.taken ?? [];
  if (!Array.isArray(takenIn)) throw new DocError('chunk taken must be an array.');
  const taken = takenIn.map((t) => {
    const p = obj(t, 'taken tile');
    return { x: int(p.x, 'taken.x'), y: int(p.y, 'taken.y') };
  });
  return {
    schema: schema(o, 'chunk'),
    cx: int(o.cx, 'chunk.cx'),
    cy: int(o.cy, 'chunk.cy'),
    version: int(o.version, 'chunk.version'),
    tiles,
    taken,
  };
}

/**
 * Edge in px of the image variant drawn at LOD `level` (1..n): `variantSizesPx[level - 1]`, where
 * `variantSizesPx` is `limits.images.variant_sizes_px` from `/v1/config`.
 */
export function variantPx(variantSizesPx: readonly number[], level: number): number {
  const px = level >= 1 ? variantSizesPx[level - 1] : undefined;
  if (px === undefined) throw new DocError(`No image variant for LOD ${level}.`);
  return px;
}

/** Bucket key of the image variant for LOD `level` (1..n). */
export function imageObjectKey(
  imageId: string,
  level: number,
  variantSizesPx: readonly number[],
): string {
  return `i/${encodeURIComponent(imageId)}/${variantPx(variantSizesPx, level)}.webp`;
}
