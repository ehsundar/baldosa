/**
 * The picture somebody is about to put on the wall, kept on this device until it is up (ADR-0063): the
 * tile, the square crop and its name. It outlives the trip to the sign-in page and a closed tab. One per
 * device; IndexedDB, because a picture does not fit in localStorage. Where that is missing or full the
 * draft lives as long as the page.
 */
import type { Tile } from '../../grid/math';

export interface Draft {
  readonly tile: Tile;
  readonly title: string;
  /** The square crop, already oriented; never the original. */
  readonly picture: Blob;
  /** Idempotency key of the save below, so that trying again saves once. */
  readonly key: string;
  /** The uploaded picture and the saved ad, once they are there. */
  readonly imageId: string | null;
  readonly documentId: string | null;
  /** Who it belongs to: whoever made it signed in, or signed in with it. `null` until then. */
  readonly owner: string | null;
  /** When they left for the sign-in page with it (ms): go on when they are back soon after. */
  readonly leftAt: number | null;
}

export interface DraftStore {
  load(): Promise<Draft | null>;
  save(draft: Draft): Promise<void>;
  clear(): Promise<void>;
}

export function memoryDrafts(): DraftStore {
  let kept: Draft | null = null;
  return {
    load: () => Promise.resolve(kept),
    save: (draft) => {
      kept = draft;
      return Promise.resolve();
    },
    clear: () => {
      kept = null;
      return Promise.resolve();
    },
  };
}

const DB = 'tiles';
const STORE = 'draft';
const KEY = 'draft';

function done<T>(request: IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => {
      resolve(request.result);
    };
    request.onerror = () => {
      reject(request.error ?? new Error('IndexedDB failed.'));
    };
  });
}

function open(factory: IDBFactory): Promise<IDBDatabase> {
  const request = factory.open(DB, 1);
  request.onupgradeneeded = () => {
    request.result.createObjectStore(STORE);
  };
  return done(request);
}

/** What was stored, if this version can still read it. */
function isDraft(v: unknown): v is Draft {
  const d = v as Partial<Draft> | null | undefined;
  return (
    typeof d === 'object' &&
    d !== null &&
    d.picture instanceof Blob &&
    typeof d.title === 'string' &&
    typeof d.key === 'string' &&
    (d.owner === null || typeof d.owner === 'string') &&
    (d.leftAt === null || typeof d.leftAt === 'number') &&
    Number.isSafeInteger(d.tile?.x) &&
    Number.isSafeInteger(d.tile?.y)
  );
}

export function deviceDrafts(
  factory = (globalThis as { indexedDB?: IDBFactory }).indexedDB,
): DraftStore {
  const memory = memoryDrafts();
  if (!factory) return memory;
  const run = async <T>(
    mode: IDBTransactionMode,
    work: (store: IDBObjectStore) => IDBRequest<T>,
  ): Promise<T> => {
    const db = await open(factory);
    try {
      return await done(work(db.transaction(STORE, mode).objectStore(STORE)));
    } finally {
      db.close();
    }
  };
  const warn = (err: unknown): void => {
    console.warn('tiles: the draft is only kept in memory', err);
  };
  return {
    async load() {
      try {
        const found: unknown = await run('readonly', (s) => s.get(KEY));
        if (isDraft(found)) return found;
      } catch (err) {
        warn(err);
      }
      return memory.load();
    },
    async save(draft) {
      await memory.save(draft);
      await run('readwrite', (s) => s.put(draft, KEY)).catch(warn);
    },
    async clear() {
      await memory.clear();
      await run('readwrite', (s) => s.delete(KEY)).catch(warn);
    },
  };
}
