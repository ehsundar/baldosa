/**
 * Chunk cache (tiles/docs/grid-and-rendering.md §5, §7.3). Chunk documents are immutable per version and
 * read from the bucket: `c/{cx}_{cy}/v{n}.json`, with `n` from `world.json`. Chunks absent from
 * `world.json` are empty and never fetched. A stale version stays drawable until its successor
 * arrives, so a world refresh never blanks the wall.
 */
import { parseChunkDoc, type ChunkDoc, type ChunkTile, type WorldDoc } from './docs';
import { LruMap } from './lru';
import { chunkKey, chunkObjectKey, chunkOf } from './math';

/** Chunk documents kept in memory (§7.3). */
export const CHUNK_CACHE_CAPACITY = 256;
/** Concurrent chunk requests. */
export const CHUNK_MAX_CONCURRENT = 6;
/** Longest wait before retrying a chunk that failed to load. */
export const CHUNK_RETRY_MS = 5_000;
/**
 * The first retry: an action names a chunk's new version a moment before the publisher has written it
 * (tiles/docs/published-content.md §8), and someone is waiting to see their tile. Doubles up to
 * `CHUNK_RETRY_MS`.
 */
export const CHUNK_FIRST_RETRY_MS = 250;

export interface ChunkEntry {
  readonly key: string;
  readonly doc: ChunkDoc;
  /** Occupied tiles by local index `local_y × chunk_size + local_x`. */
  readonly byLocal: ReadonlyMap<number, ChunkTile>;
  /** Tiles without a picture that are not free, by local index. */
  readonly taken: ReadonlySet<number>;
}

export interface ChunkStoreOptions {
  readonly fetchFn: typeof fetch;
  readonly cdnBaseUrl: string;
  readonly chunkSize: number;
  readonly capacity?: number;
  readonly maxConcurrent?: number;
  readonly retryMs?: number;
  readonly firstRetryMs?: number;
  readonly now?: () => number;
  /** A chunk (new or a newer version) became available. */
  readonly onLoaded?: (entry: ChunkEntry) => void;
  /** A chunk left the cache (LRU, or it became empty); release anything derived from it. */
  readonly onEvict?: (entry: ChunkEntry) => void;
  /** `retryInMs`: when `request` will try this chunk again. */
  readonly onError?: (key: string, err: unknown, retryInMs: number) => void;
}

export class ChunkStore {
  private readonly cache: LruMap<string, ChunkEntry>;
  private versions: Readonly<Record<string, number>> = {};
  private readonly inFlight = new Map<string, number>();
  private readonly failed = new Map<
    string,
    { readonly at: number; readonly version: number; readonly waitMs: number }
  >();
  private queue: string[] = [];

  constructor(private readonly opts: ChunkStoreOptions) {
    this.cache = new LruMap(opts.capacity ?? CHUNK_CACHE_CAPACITY, (_key, entry) =>
      opts.onEvict?.(entry),
    );
  }

  get chunkSize(): number {
    return this.opts.chunkSize;
  }

  get cachedCount(): number {
    return this.cache.size;
  }

  get pendingCount(): number {
    return this.inFlight.size + this.queue.length;
  }

  /** Applies a new `world.json`: chunks that are now empty are dropped. */
  setWorld(world: WorldDoc): void {
    this.versions = world.chunks;
    for (const key of [...this.cache.keys()]) {
      if (!(key in world.chunks)) this.cache.delete(key);
    }
    this.queue = this.queue.filter((key) => key in world.chunks);
    // A new version is worth asking for at once; the same one keeps its place in the back-off.
    for (const [key, f] of this.failed) {
      if (world.chunks[key] !== f.version) this.failed.delete(key);
    }
  }

  /** The published version of a chunk, or `undefined` if it is empty. */
  versionOf(key: string): number | undefined {
    return this.versions[key];
  }

  /** Whether the cached chunk is at (or past) its published version. */
  isCurrent(key: string): boolean {
    const version = this.versions[key];
    const cached = this.cache.peek(key);
    return version !== undefined && cached !== undefined && cached.doc.version >= version;
  }

  /** The cached chunk (possibly an older version while the newer one loads), touching its recency. */
  get(key: string): ChunkEntry | undefined {
    return this.cache.get(key);
  }

  /** The occupied tile at canonical `(x, y)`, if its chunk is loaded. */
  tileAt(x: number, y: number): ChunkTile | undefined {
    const c = chunkOf(x, y, this.opts.chunkSize);
    return this.cache.peek(c.key)?.byLocal.get(c.local_y * this.opts.chunkSize + c.local_x);
  }

  /** Whether canonical `(x, y)` shows nothing and is not free either, if its chunk is loaded. */
  isTaken(x: number, y: number): boolean {
    const c = chunkOf(x, y, this.opts.chunkSize);
    const local = c.local_y * this.opts.chunkSize + c.local_x;
    return this.cache.peek(c.key)?.taken.has(local) ?? false;
  }

  /**
   * Ensures the given chunks are loaded at their published version, in the order given (nearest
   * first). Replaces the pending queue: chunks no longer wanted are not fetched.
   */
  request(keys: Iterable<string>): void {
    const now = (this.opts.now ?? Date.now)();
    const queue: string[] = [];
    const seen = new Set<string>();
    for (const key of keys) {
      if (seen.has(key)) continue;
      seen.add(key);
      const version = this.versions[key];
      if (version === undefined) continue;
      if (this.cache.peek(key)?.doc.version === version) continue;
      if (this.inFlight.get(key) === version) continue;
      const failed = this.failed.get(key);
      if (failed?.version === version && now - failed.at < failed.waitMs) continue;
      queue.push(key);
    }
    this.queue = queue;
    this.pump();
  }

  private pump(): void {
    const max = this.opts.maxConcurrent ?? CHUNK_MAX_CONCURRENT;
    while (this.inFlight.size < max && this.queue.length > 0) {
      const key = this.queue.shift();
      if (key === undefined) break;
      const version = this.versions[key];
      if (version === undefined || this.inFlight.has(key)) continue;
      this.inFlight.set(key, version);
      void this.load(key, version);
    }
  }

  private async load(key: string, version: number): Promise<void> {
    const [cxText, cyText] = key.split(',');
    const url = `${this.opts.cdnBaseUrl}/${chunkObjectKey(Number(cxText), Number(cyText), version)}`;
    try {
      const res = await this.opts.fetchFn(url);
      if (!res.ok) throw new Error(`GET ${url} failed with ${res.status}.`);
      const doc = parseChunkDoc(await res.json());
      if (chunkKey(doc.cx, doc.cy) !== key) throw new Error(`Chunk ${url} has the wrong key.`);
      // The world may have moved on (or emptied the chunk) while this was in flight.
      if (this.versions[key] === undefined) return;
      const current = this.cache.peek(key);
      if (current && current.doc.version >= doc.version) return;
      const entry = this.makeEntry(key, doc);
      this.cache.set(key, entry);
      this.failed.delete(key);
      this.opts.onLoaded?.(entry);
    } catch (err) {
      const before = this.failed.get(key);
      const waitMs = Math.min(
        before?.version === version
          ? before.waitMs * 2
          : (this.opts.firstRetryMs ?? CHUNK_FIRST_RETRY_MS),
        this.opts.retryMs ?? CHUNK_RETRY_MS,
      );
      this.failed.set(key, { at: (this.opts.now ?? Date.now)(), version, waitMs });
      this.opts.onError?.(key, err, waitMs);
    } finally {
      this.inFlight.delete(key);
      this.pump();
    }
  }

  private makeEntry(key: string, doc: ChunkDoc): ChunkEntry {
    const size = this.opts.chunkSize;
    const byLocal = new Map<number, ChunkTile>();
    for (const tile of doc.tiles) {
      const c = chunkOf(tile.x, tile.y, size);
      if (c.key !== key) continue; // ignore tiles that do not belong to this chunk
      byLocal.set(c.local_y * size + c.local_x, tile);
    }
    const taken = new Set<number>();
    for (const { x, y } of doc.taken) {
      const c = chunkOf(x, y, size);
      const local = c.local_y * size + c.local_x;
      if (c.key === key && !byLocal.has(local)) taken.add(local);
    }
    return { key, doc, byLocal, taken };
  }
}
