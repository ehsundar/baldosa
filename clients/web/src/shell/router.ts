/**
 * History API routing for deep links (docs/03-grid-and-rendering.md §7.2).
 *
 * - `/@x,y` opened from a shared link centres the camera on that tile and selects it.
 * - Panning with nothing selected rewrites the URL to the centre tile with `replaceState`
 *   (throttled), marked `{ kind: 'view' }` so a reload restores the view without selecting a tile.
 * - Selecting a tile pushes `/@x,y` (`{ kind: 'tile' }`), so Back returns to the previous state.
 */
import { formatDeepLink, parseDeepLink } from '../grid/deeplink';
import type { Tile } from '../grid/math';

/** Minimum time between URL rewrites while panning. */
export const URL_UPDATE_THROTTLE_MS = 500;

export type RouteKind = 'view' | 'tile';

export interface Route {
  readonly tile: Tile;
  readonly kind: RouteKind;
}

interface HistoryState {
  baldosa?: RouteKind;
}

export interface RouterDeps {
  readonly location: Pick<Location, 'pathname' | 'search' | 'hash'>;
  readonly history: Pick<History, 'pushState' | 'replaceState' | 'state'>;
  readonly now?: () => number;
  readonly setTimer?: (fn: () => void, ms: number) => unknown;
  readonly clearTimer?: (handle: unknown) => void;
}

/** Reads the current route; `null` when the path is not a deep link. */
export function readRoute(deps: Pick<RouterDeps, 'location' | 'history'>): Route | null {
  const tile = parseDeepLink(deps.location.pathname);
  if (!tile) return null;
  const state = deps.history.state as HistoryState | null;
  return { tile, kind: state?.baldosa === 'view' ? 'view' : 'tile' };
}

export class Router {
  private lastWrite = Number.NEGATIVE_INFINITY;
  private timer: unknown = null;
  private pendingView: Tile | null = null;

  constructor(private readonly deps: RouterDeps) {}

  current(): Route | null {
    return readRoute(this.deps);
  }

  /** A tile was selected: push its deep link (unless it is already the current tile route). */
  selectTile(tile: Tile): void {
    this.cancelPending();
    const path = formatDeepLink(tile.x, tile.y);
    const cur = this.current();
    const state: HistoryState = { baldosa: 'tile' };
    if (cur?.kind === 'tile' && cur.tile.x === tile.x && cur.tile.y === tile.y) return;
    this.deps.history.pushState(state, '', path + this.suffix());
  }

  /** The selection was cleared: keep the URL but mark it as a plain view. */
  clearSelection(tile: Tile): void {
    this.cancelPending();
    this.write(tile);
  }

  /** The view moved: rewrite the URL to the centre tile, at most once per throttle window. */
  viewChanged(tile: Tile): void {
    const now = (this.deps.now ?? Date.now)();
    this.pendingView = tile;
    const wait = this.lastWrite + URL_UPDATE_THROTTLE_MS - now;
    if (wait <= 0) {
      this.flush();
      return;
    }
    if (this.timer === null) {
      const set = this.deps.setTimer ?? ((fn, ms) => setTimeout(fn, ms));
      this.timer = set(() => {
        this.timer = null;
        this.flush();
      }, wait);
    }
  }

  dispose(): void {
    this.cancelPending();
  }

  private flush(): void {
    const tile = this.pendingView;
    this.pendingView = null;
    if (tile) this.write(tile);
  }

  private write(tile: Tile): void {
    this.lastWrite = (this.deps.now ?? Date.now)();
    const path = formatDeepLink(tile.x, tile.y);
    const cur = this.current();
    if (cur?.kind === 'view' && cur.tile.x === tile.x && cur.tile.y === tile.y) return;
    const state: HistoryState = { baldosa: 'view' };
    this.deps.history.replaceState(state, '', path + this.suffix());
  }

  private cancelPending(): void {
    if (this.timer !== null) {
      const clear =
        this.deps.clearTimer ??
        ((h) => {
          clearTimeout(h as ReturnType<typeof setTimeout>);
        });
      clear(this.timer);
    }
    this.timer = null;
    this.pendingView = null;
  }

  /** Keeps the query (e.g. `?fixture=64`) across URL rewrites; the hash is dropped. */
  private suffix(): string {
    return this.deps.location.search;
  }
}
