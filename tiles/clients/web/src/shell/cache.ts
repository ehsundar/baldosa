/**
 * In-memory screen cache (bui/docs/server-driven-ui.md §8): the last document and `ETag` per route,
 * so a cached screen renders instantly while it is revalidated (stale-while-revalidate). Entries are
 * dropped when an invalidation key they depend on (`refresh.keys`) is invalidated; keys match by exact
 * string equality.
 */
import { LruMap } from '../grid/lru';
import type { Screen } from '@ehsandar/bui';

/** Screens kept in memory; small documents (< 100 KB each, §15). */
export const SCREEN_CACHE_ENTRIES = 64;

export interface CachedScreen {
  readonly screen: Screen;
  readonly etag: string | null;
}

export function screenKeys(screen: Screen): readonly string[] {
  return screen.refresh?.keys ?? [];
}

/** Whether a screen depends on any of `keys` (exact match). */
export function dependsOn(screen: Screen, keys: ReadonlySet<string>): boolean {
  return screenKeys(screen).some((k) => keys.has(k));
}

export class ScreenCache {
  private readonly entries = new LruMap<string, CachedScreen>(SCREEN_CACHE_ENTRIES);

  get(route: string): CachedScreen | undefined {
    return this.entries.get(route);
  }

  put(route: string, entry: CachedScreen): void {
    this.entries.set(route, entry);
  }

  delete(route: string): void {
    this.entries.delete(route);
  }

  /** Drops every entry depending on one of `keys`. */
  invalidate(keys: ReadonlySet<string>): void {
    for (const route of [...this.entries.keys()]) {
      const entry = this.entries.peek(route);
      if (entry && dependsOn(entry.screen, keys)) this.entries.delete(route);
    }
  }

  clear(): void {
    this.entries.clear();
  }
}
