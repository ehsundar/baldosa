/**
 * History API routing for deep links (tiles/docs/grid-and-rendering.md §7.2).
 *
 * - `/@x,y` opened from a shared link centres the camera on that tile and selects it; `/@x,y,{z}z`
 *   also restores the zoom (tile size in dp).
 * - Panning or zooming with nothing selected rewrites the URL to the centre tile and zoom with
 *   `replaceState` (throttled), marked `{ kind: 'view' }` so a reload restores the view without
 *   selecting a tile.
 * - Selecting a tile pushes `/@x,y,{z}z` (`{ kind: 'tile' }`), so Back returns to the previous state.
 */
import { formatDeepLink, parseDeepLinkPath } from '../grid/deeplink';
import type { Tile } from '../grid/math';
import { shellSearch } from './navigator';

/** Minimum time between URL rewrites while panning. */
export const URL_UPDATE_THROTTLE_MS = 500;

export type RouteKind = 'view' | 'tile';

export interface Route {
  readonly tile: Tile;
  readonly kind: RouteKind;
  /** Tile size in dp from the link, or `null` to keep the current zoom. */
  readonly zoom: number | null;
}

/** The view a URL records: the centre (or selected) tile and the zoom in dp. */
export interface View {
  readonly tile: Tile;
  readonly zoom: number | null;
}

interface HistoryState {
  tiles?: RouteKind;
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
  const link = parseDeepLinkPath(deps.location.pathname);
  if (!link) return null;
  const state = deps.history.state as HistoryState | null;
  return {
    tile: { x: link.x, y: link.y },
    kind: state?.tiles === 'view' ? 'view' : 'tile',
    zoom: link.zoom_dp,
  };
}

export class Router {
  private lastWrite = Number.NEGATIVE_INFINITY;
  private timer: unknown = null;
  private pendingView: View | null = null;

  constructor(private readonly deps: RouterDeps) {}

  current(): Route | null {
    return readRoute(this.deps);
  }

  /** A tile was selected: push its deep link (unless it is already the current tile route). */
  selectTile(tile: Tile, zoom: number | null = null): void {
    this.cancelPending();
    const path = formatDeepLink(tile.x, tile.y, zoom);
    const cur = this.current();
    const state: HistoryState = { tiles: 'tile' };
    if (cur?.kind === 'tile' && cur.tile.x === tile.x && cur.tile.y === tile.y) return;
    this.deps.history.pushState(state, '', path + this.suffix());
  }

  /** The selection was cleared: keep the URL but mark it as a plain view. */
  clearSelection(tile: Tile, zoom: number | null = null): void {
    this.cancelPending();
    this.write({ tile, zoom });
  }

  /** The view moved or zoomed: rewrite the URL, at most once per throttle window. */
  viewChanged(tile: Tile, zoom: number | null = null): void {
    const now = (this.deps.now ?? Date.now)();
    this.pendingView = { tile, zoom };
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
    const view = this.pendingView;
    this.pendingView = null;
    if (view) this.write(view);
  }

  private write({ tile, zoom }: View): void {
    this.lastWrite = (this.deps.now ?? Date.now)();
    const path = formatDeepLink(tile.x, tile.y, zoom);
    if (this.deps.location.pathname === path && this.current()?.kind === 'view') return;
    const state: HistoryState = { tiles: 'view' };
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

  /** Keeps the shell's dev parameters (e.g. `?fixture=64`) across URL rewrites, never a screen's
   * query (`?rental=…`); the hash is dropped. */
  private suffix(): string {
    return shellSearch(this.deps.location.search);
  }
}

/**
 * Where the admin's own pages are: the admin site (ADR-0024), whose "Today" also shows what waits in other
 * apps. Its sheets about one picture (`/admin/listings/…/hide`) stay on the wall.
 */
export function adminSite(route: string): string | null {
  return route === '/admin' ? '/admin/tiles' : null;
}
