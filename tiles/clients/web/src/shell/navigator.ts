/**
 * The screen stack around the wall (bui/docs/server-driven-ui.md §4.3, §6, §8) and the shell's
 * implementation of `BuiHost`.
 *
 * URLs (History API):
 * - `/@x,y` — the wall (the existing `Router`); with a tile selected, the tile sheet is the base of
 *   the stack. `/tile/x/y` opens the same sheet (and focuses the wall on the tile).
 * - Every other screen route (`/me`, `/wallet`, `/sign-in`, `/dev/gallery`…) is pushed with history
 *   state `{ tiles: 'screen', depth }`, `depth` = its 1-based position among screen entries, so
 *   Back pops it and Forward / reload restores it.
 */
import {
  type Action,
  type ActionResult,
  BUI_VERSION,
  type BuiHost,
  type Confirm,
  enumOr,
  type FormValue,
  GENERIC_ERROR,
  type GridZoom,
  type Presentation,
  runAction,
  type Screen,
  type Toast,
} from '@ehsandar/bui';
import { DocumentError, HttpError, isRoute, type ApiClient } from '../api';
import { dependsOn, ScreenCache } from './cache';
import { parseDeepLinkPath } from '../grid/deeplink';
import type { Tile } from '../grid/math';
import type { AuthController } from './auth';
import { parseTileRoute, tileRoute } from './tile-sheet';

/**
 * What a screen is told about where it is opened from: "Write to us" gets the route the person was on, and You
 * leaves "Put Baldosa on your home screen" out when it is there already.
 */
export function withContext(route: string, from: string, installed: boolean): string {
  if (route === '/contact') return `${route}?about=${encodeURIComponent(from)}`;
  if (route === '/me' && installed) return `${route}?installed=1`;
  return route;
}

export type EntryKind = 'screen' | 'tile';
export type EntryPresentation = 'push' | 'sheet' | 'full_screen' | 'root';

export interface Entry {
  readonly key: number;
  readonly kind: EntryKind;
  route: string;
  presentation: EntryPresentation;
  screen: Screen | null;
  status: 'loading' | 'ready' | 'error';
  error: string | null;
  /** The entry pushed a history entry (Back pops it). */
  pushed: boolean;
  /** For tile entries: the tile. */
  readonly tile: Tile | null;
  /** Local sign-in sheet: the action to run after signing in. */
  readonly afterSignIn?: Action | null;
}

/** The wall as the navigator sees it (absent when WebGL2 is unavailable). */
export interface WallPort {
  /** Centres on a tile and selects it (which opens the tile sheet via `openTile`). */
  goTo(tile: Tile): void;
  deselect(): void;
  focus(tile: Tile, zoom: GridZoom | null): void;
  published(versions: Readonly<Record<string, number>>): void;
  refreshChunks(): void;
  /** The grid URL to return to when the stack closes (`/@x,y` of the centre). */
  homeUrl(): string;
}

/** Shell UI the navigator drives. */
export interface ShellUi {
  toast(toast: Toast): void;
  confirm(confirm: Confirm): Promise<boolean>;
  openUrl(url: string): void;
  share(url: string, text: string | null): Promise<void>;
  copy(text: string): Promise<boolean>;
}

/** Screens answered locally (dev gallery, the native sign-in sheet). */
export interface LocalScreens {
  screen(route: string): Screen | null;
  /** An `ActionResult` for actions sent from local screens, or `null` to use the API. */
  action(actionId: string, body: Record<string, FormValue>, fromRoute: string): ActionResult | null;
}

export interface NavigatorDeps {
  readonly api: ApiClient;
  readonly auth: AuthController;
  readonly history: Pick<History, 'pushState' | 'replaceState' | 'back' | 'state'>;
  readonly location: Pick<Location, 'pathname' | 'search'>;
  readonly ui: ShellUi;
  /** Leaves for the platform sign-in page, which comes back to `route`. */
  readonly leaveToSignIn: (route: string) => void;
  /** Whether the app is open from a home screen. */
  readonly installed?: () => boolean;
  readonly local?: LocalScreens;
  /** Routes the app answers on the device; `true` when it has taken this one. */
  readonly takeRoute?: (route: string) => boolean;
  /** Leaves for a route that lives in another app on this origin; `true` when it has. */
  readonly leaveFor?: (route: string) => boolean;
  /** Loads the tile sheet for a tile (public part + viewer-specific part). */
  readonly loadTile: (tile: Tile) => Promise<Screen>;
  /** An action went through. */
  readonly onDone?: (actionId: string, values: Record<string, FormValue>) => void;
  readonly onChange: () => void;
}

interface HistoryState {
  tiles?: string;
  depth?: number;
}

/** The invalidation key of a tile (`tile:3:-4`, docs/12 §8). */
export function tileKey(tile: Tile): string {
  return `tile:${tile.x}:${tile.y}`;
}

/** Whether an invalidation key concerns the wall's published data. */
export function touchesWall(key: string): boolean {
  return key.startsWith('chunk:') || key.startsWith('tile:');
}

/** A link to a code (`/code/SPRING30`) opens the screen where codes are typed, filled in. */
export function codeRoute(path: string): string | null {
  const code = /^\/code\/([^/]+)$/u.exec(path)?.[1];
  return code === undefined ? null : `/coins/code?code=${code}`;
}

/** Query parameters that belong to the shell (dev/profiling modes), never to a screen route. */
export const SHELL_PARAMS: readonly string[] = ['fixture', 'bench'];

/** `search` without the shell's own parameters (`?fixture=64&rental=1` → `?rental=1`). */
export function screenSearch(search: string): string {
  const params = new URLSearchParams(search);
  for (const p of SHELL_PARAMS) params.delete(p);
  const q = params.toString();
  return q === '' ? '' : `?${q}`;
}

/**
 * Only the shell's own parameters of `search` (`?fixture=64&rental=1` → `?fixture=64`): wall URLs
 * keep dev modes across reloads but never a screen's query.
 */
export function shellSearch(search: string): string {
  const current = new URLSearchParams(search);
  const params = new URLSearchParams();
  for (const p of SHELL_PARAMS) {
    const v = current.get(p);
    if (v !== null) params.set(p, v);
  }
  const q = params.toString();
  return q === '' ? '' : `?${q}`;
}

/** A screen route as a URL, carrying the shell's own parameters along (dev modes survive reloads). */
export function urlForRoute(route: string, search: string): string {
  const current = new URLSearchParams(search);
  const [path = route, query = ''] = route.split('?');
  const params = new URLSearchParams(query);
  for (const p of SHELL_PARAMS) {
    const v = current.get(p);
    if (v !== null) params.set(p, v);
  }
  const q = params.toString();
  return q === '' ? path : `${path}?${q}`;
}

/**
 * Route of the native sign-in sheet (the API also serves `/sign-in`; this one is local). It is for
 * people who opened a member screen signed out; a button that says "Sign in" goes straight there.
 */
export const SIGN_IN_ROUTE = '/sign-in';

const LOAD_ERROR = 'This screen could not be loaded.';

function signInScreen(): Screen {
  return {
    bui: BUI_VERSION,
    id: 'sign_in',
    route: SIGN_IN_ROUTE,
    presentation: 'sheet',
    title: 'Sign in',
    detents: ['medium', 'large'],
    body: [
      {
        type: 'text',
        text: 'Your tiles and coins are kept under your name. Looking around needs no account.',
      },
      {
        type: 'native',
        island: 'sign_in',
        props: { providers: ['google', 'email'] },
        fallback: {
          type: 'banner',
          tone: 'warning',
          text: 'Signing in is not available in this browser.',
        },
      },
      {
        type: 'rich_text',
        spans: [
          { text: 'By signing in you agree to the ' },
          {
            text: 'rules and privacy page',
            link: { type: 'navigate', route: '/pages/help/rules' },
          },
          { text: '.' },
        ],
      },
    ],
  };
}

export class Navigator implements BuiHost {
  private entries: Entry[] = [];
  private nextKey = 1;
  private readonly cache = new ScreenCache();
  private wall: WallPort | null = null;
  /** Number of screen navigations in flight (shows progress). */
  private loading = 0;
  /** The action that signs out has a toast of its own ("Signed out everywhere."). */
  private saidWhy = false;

  constructor(private readonly deps: NavigatorDeps) {
    deps.auth.subscribe((state, previous) => {
      if (previous === undefined && state === null) return;
      this.onAuthChange(state !== null, previous != null);
    });
  }

  setWall(wall: WallPort | null): void {
    this.wall = wall;
  }

  get stack(): readonly Entry[] {
    return this.entries;
  }

  get top(): Entry | null {
    return this.entries.at(-1) ?? null;
  }

  /** Whether any screen (other than the tile sheet) is open. */
  get hasScreens(): boolean {
    return this.screenDepth() > 0;
  }

  get busy(): boolean {
    return this.loading > 0;
  }

  private changed(): void {
    this.deps.onChange();
  }

  private screenDepth(): number {
    return this.entries.filter((e) => e.kind === 'screen').length;
  }

  private stateFor(depth: number): HistoryState {
    return { tiles: 'screen', depth };
  }

  // --- Routing -------------------------------------------------------------------------------

  /**
   * Applies the current URL (start-up and `popstate`). Returns true when the URL is a screen route
   * the navigator owns (the wall's `Router` handles `/@x,y` and the bare root).
   */
  syncFromLocation(): boolean {
    const path = this.deps.location.pathname;
    const route = codeRoute(path) ?? path + screenSearch(this.deps.location.search);
    const tile = parseTileRoute(path);
    if (tile) {
      this.entries = this.entries.filter((e) => e.kind === 'tile');
      if (this.wall) this.wall.goTo(tile);
      else this.openTile(tile);
      this.changed();
      return true;
    }
    if (path === '/' || parseDeepLinkPath(path)) {
      // Back to the wall: drop every screen; the tile entry follows the wall's selection.
      if (this.screenDepth() > 0) {
        this.entries = this.entries.filter((e) => e.kind === 'tile');
        this.afterTopChange();
      }
      return false;
    }
    const state = this.deps.history.state as HistoryState | null;
    const depth =
      state?.tiles === 'screen' && Number.isInteger(state.depth) ? (state.depth ?? 1) : 1;
    // Back: pop entries above `depth`.
    let popped = false;
    while (this.screenDepth() > depth) {
      this.entries.pop();
      popped = true;
    }
    const top = this.top;
    if (top?.kind === 'screen' && top.route === route) {
      if (popped) this.afterTopChange();
      return true;
    }
    // Forward, reload or a deep link: show the URL's screen without pushing history.
    if (this.screenDepth() >= depth) this.entries.pop();
    void this.open(route, null, { history: 'none' });
    return true;
  }

  // --- BuiHost -------------------------------------------------------------------------------

  async navigate(route: string, presentation: Presentation | null): Promise<void> {
    if (!isRoute(route)) return;
    const path = route.split('?')[0] ?? route;
    const tile = parseTileRoute(path);
    if (tile) {
      this.entries = this.entries.filter((e) => e.kind === 'tile');
      if (this.wall) this.wall.goTo(tile);
      else this.openTile(tile);
      this.changed();
      return;
    }
    const at = parseDeepLinkPath(path);
    if (at) {
      this.gridFocus(at.x, at.y, null);
      return;
    }
    if (this.deps.takeRoute?.(route)) return;
    const installed = this.deps.installed?.() ?? false;
    const to = withContext(route, this.top?.route ?? this.homeUrl(), installed);
    await this.open(to, presentation, { history: 'push' });
  }

  dismiss(): void {
    const top = this.top;
    if (!top) return;
    if (top.kind === 'tile') {
      this.entries = [];
      this.wall?.deselect();
      this.changed();
      return;
    }
    if (top.pushed) {
      // popstate pops the entry (`syncFromLocation`).
      this.deps.history.back();
      return;
    }
    this.entries.pop();
    this.replaceUrlWithTop();
    this.afterTopChange();
  }

  /** Close button / Escape on the base: closes every screen and the tile sheet. */
  closeAll(): void {
    if (this.entries.length === 0) return;
    const hadTile = this.entries.some((e) => e.kind === 'tile');
    this.entries = [];
    if (hadTile) this.wall?.deselect();
    this.deps.history.replaceState({ tiles: 'view' }, '', this.homeUrl());
    this.changed();
  }

  replace(from: Screen, to: Screen): void {
    const entry = this.entries.find((e) => e.screen === from);
    if (!entry) return;
    entry.screen = to;
    if (entry.kind === 'screen' && isRoute(to.route)) {
      entry.route = to.route;
      if (entry === this.top) {
        this.deps.history.replaceState(this.stateFor(this.screenDepth()), '', this.url(to.route));
      }
    }
    this.changed();
  }

  fetchFile(path: string): Promise<Blob> {
    return this.deps.api.file(path);
  }

  async fetchScreen(route: string): Promise<Screen> {
    const local = this.deps.local?.screen(route);
    if (local) return local;
    const cached = this.cache.get(route);
    const res = await this.deps.api.screen(route, cached?.etag ?? null);
    if (res.kind === 'not_modified' && cached) return cached.screen;
    if (res.kind === 'not_modified')
      throw new DocumentError(`${route}: 304 without a cached copy.`);
    this.cache.put(route, { screen: res.screen, etag: res.etag });
    return res.screen;
  }

  async postAction(
    actionId: string,
    body: Record<string, FormValue>,
    idempotencyKey: string,
    fromRoute: string,
  ): Promise<ActionResult> {
    const local = this.deps.local?.action(actionId, body, fromRoute);
    if (local) return local;
    const result = await this.deps.api.action(actionId, body, idempotencyKey);
    if (result.status === 'ok') {
      this.deps.onDone?.(actionId, body);
      this.saidWhy = result.then?.type === 'sign_out' && result.toast != null;
    }
    return result;
  }

  openUrl(url: string): void {
    this.deps.ui.openUrl(url);
  }

  share(url: string, text: string | null): Promise<void> {
    return this.deps.ui.share(url, text);
  }

  copy(text: string): Promise<boolean> {
    return this.deps.ui.copy(text);
  }

  toast(toast: Toast): void {
    this.deps.ui.toast(toast);
  }

  confirm(confirm: Confirm): Promise<boolean> {
    return this.deps.ui.confirm(confirm);
  }

  /**
   * Invalidation keys (docs/12 §8), exact match: cached screens depending on them are dropped and
   * open ones re-fetched. A tile sheet always depends on its own `tile:{x}:{y}`. Keys that touch the
   * wall (`chunk:…`, `tile:…`) also re-read `world.json`, so the grid picks up new chunk versions
   * even when the result carried no `published` map.
   */
  invalidate(keys: readonly string[]): void {
    const set = new Set(keys);
    this.cache.invalidate(set);
    if (keys.some(touchesWall)) this.wall?.refreshChunks();
    for (const entry of this.entries) {
      const own = entry.kind === 'tile' && entry.tile ? set.has(tileKey(entry.tile)) : false;
      if (own || (entry.screen && dependsOn(entry.screen, set))) void this.reload(entry);
    }
  }

  published(versions: Readonly<Record<string, number>>): void {
    this.wall?.published(versions);
  }

  /** Baldosa's own action types: `grid_focus` flies the wall to a tile (docs/12 §4.3). */
  appAction(action: Action): boolean {
    if (action.type !== 'grid_focus') return false;
    if (Number.isInteger(action.x) && Number.isInteger(action.y)) {
      const zoom = enumOr<GridZoom | 'none'>(action.zoom, ['overview', 'medium', 'close'], 'none');
      this.gridFocus(action.x, action.y, zoom === 'none' ? null : zoom);
    }
    return true;
  }

  gridFocus(x: number, y: number, zoom: GridZoom | null): void {
    this.closeAll();
    this.wall?.focus({ x, y }, zoom);
  }

  /** A sign-in button: straight to the platform sign-in page, and back to where `then` goes. */
  signIn(then: Action | null): void {
    const route =
      then?.type === 'navigate' && then.route.startsWith('/')
        ? then.route
        : this.top?.kind === 'screen' && this.top.afterSignIn === undefined
          ? this.top.route
          : this.homeUrl();
    this.deps.leaveToSignIn(route);
  }

  sessionEnded(): void {
    this.askToSignIn(null);
  }

  /** The sign-in sheet: says why, and leaves only when the visitor presses its button. */
  private askToSignIn(then: Action | null): void {
    const screen = this.deps.local?.screen(SIGN_IN_ROUTE) ?? signInScreen();
    const entry = this.makeEntry('screen', SIGN_IN_ROUTE, 'sheet', null, then);
    entry.screen = screen;
    entry.status = 'ready';
    this.push(entry);
  }

  /**
   * Where the platform sign-in page should send the visitor back to (an app route): the sign-in
   * sheet's `navigate` follow-up if it has one, else whatever is under the sheet, else the wall.
   */
  signInReturnRoute(): string {
    const index = this.entries.findIndex((e) => e.afterSignIn !== undefined);
    const sheet = index >= 0 ? this.entries[index] : undefined;
    const then = sheet?.afterSignIn;
    if (then?.type === 'navigate' && typeof then.route === 'string' && then.route.startsWith('/'))
      return then.route;
    const below = index > 0 ? this.entries[index - 1] : undefined;
    if (below && below.route !== SIGN_IN_ROUTE) return below.route;
    return this.homeUrl();
  }

  async signOut(): Promise<void> {
    const said = this.saidWhy;
    this.saidWhy = false;
    try {
      await this.deps.auth.signOut();
    } catch (err) {
      console.warn('tiles: sign-out failed', err);
      this.toast({ text: GENERIC_ERROR, tone: 'danger' });
      return;
    }
    this.closeAll();
    if (!said) this.toast({ text: 'Signed out.', tone: 'neutral' });
  }

  // --- Tile sheet ------------------------------------------------------------------------------

  /** The wall's selection changed: the tile sheet becomes the base of the stack (or closes). */
  openTile(tile: Tile | null): void {
    if (!tile) {
      if (this.entries.some((e) => e.kind === 'tile')) {
        this.entries = [];
        this.changed();
      }
      return;
    }
    const current = this.entries[0];
    if (current?.kind === 'tile' && current.tile?.x === tile.x && current.tile.y === tile.y) {
      this.entries = [current];
      this.changed();
      return;
    }
    const entry = this.makeEntry('tile', tileRoute(tile.x, tile.y), 'sheet', tile);
    this.entries = [entry];
    this.changed();
    void this.reload(entry);
  }

  /** Re-fetches an entry (invalidation, `on_appear`, auth change, retry). */
  async reload(entry: Entry): Promise<void> {
    if (entry.afterSignIn !== undefined || entry.route.startsWith('/dev/')) return;
    if (!entry.screen) entry.status = 'loading';
    this.changed();
    // A `replace` navigation re-uses the entry for another route while this fetch is in flight
    // (e.g. an action's invalidation refresh racing its `then: navigate(replace)`); a result for
    // the route the entry has left must not overwrite the screen that replaced it.
    const route = entry.route;
    try {
      const screen =
        entry.kind === 'tile' && entry.tile
          ? await this.deps.loadTile(entry.tile)
          : await this.fetchScreen(route);
      if (entry.route !== route) return;
      entry.screen = screen;
      entry.status = 'ready';
      entry.error = null;
    } catch (err) {
      if (entry.route !== route) return;
      if (err instanceof HttpError && err.status === 401 && entry.kind === 'screen') {
        this.remove(entry);
        this.askToSignIn({ type: 'navigate', route: entry.route });
        return;
      }
      console.warn(`tiles: ${entry.route} failed`, err);
      if (!entry.screen) {
        entry.status = 'error';
        entry.error = LOAD_ERROR;
      }
    }
    this.changed();
  }

  // --- Internals -------------------------------------------------------------------------------

  private makeEntry(
    kind: EntryKind,
    route: string,
    presentation: EntryPresentation,
    tile: Tile | null,
    afterSignIn?: Action | null,
  ): Entry {
    return {
      key: this.nextKey++,
      kind,
      route,
      presentation,
      screen: null,
      status: 'loading',
      error: null,
      pushed: false,
      tile,
      ...(afterSignIn !== undefined ? { afterSignIn } : {}),
    };
  }

  private url(route: string): string {
    return urlForRoute(route, this.deps.location.search);
  }

  private homeUrl(): string {
    return this.wall?.homeUrl() ?? '/';
  }

  private push(entry: Entry): void {
    this.entries.push(entry);
    entry.pushed = true;
    this.deps.history.pushState(this.stateFor(this.screenDepth()), '', this.url(entry.route));
    this.changed();
  }

  private remove(entry: Entry): void {
    this.entries = this.entries.filter((e) => e !== entry);
    this.changed();
  }

  /** After popping without history: point the URL at whatever is now on top. */
  private replaceUrlWithTop(): void {
    const top = this.top;
    if (top?.kind === 'screen') {
      this.deps.history.replaceState(this.stateFor(this.screenDepth()), '', this.url(top.route));
    } else if (top?.kind === 'tile' && top.tile) {
      this.deps.history.replaceState(
        { tiles: 'tile' },
        '',
        this.url(`/@${top.tile.x},${top.tile.y}`),
      );
    } else {
      this.deps.history.replaceState({ tiles: 'view' }, '', this.homeUrl());
    }
  }

  /** The top entry changed by popping: refresh it if it asks to (`refresh.on_appear`). */
  private afterTopChange(): void {
    const top = this.top;
    if (top?.screen?.refresh?.on_appear) void this.reload(top);
    this.changed();
  }

  /** Fetches a screen and presents it (`navigate`, deep links, `popstate`). */
  private async open(
    route: string,
    override: Presentation | null,
    opts: { history: 'push' | 'none' },
  ): Promise<void> {
    if (this.deps.leaveFor?.(route)) return;
    const cached = this.cache.get(route);
    let screen: Screen;
    this.loading += 1;
    this.changed();
    try {
      screen = cached?.screen ?? (await this.fetchScreen(route));
    } catch (err) {
      if (err instanceof HttpError && err.status === 401) {
        this.askToSignIn({
          type: 'navigate',
          route,
          ...(override ? { presentation: override } : {}),
        });
        return;
      }
      console.warn(`tiles: ${route} failed`, err);
      this.toast({
        text:
          err instanceof HttpError && err.status === 403
            ? 'You do not have access to that.'
            : LOAD_ERROR,
        tone: 'danger',
      });
      return;
    } finally {
      this.loading -= 1;
      this.changed();
    }
    const presentation = override ?? screen.presentation;
    const entry = this.makeEntry('screen', route, 'push', null);
    entry.screen = screen;
    entry.status = 'ready';
    if (presentation === 'replace' && this.top?.kind === 'screen') {
      const top = this.top;
      top.screen = screen;
      top.route = route;
      top.status = 'ready';
      this.deps.history.replaceState(this.stateFor(this.screenDepth()), '', this.url(route));
      this.changed();
    } else if (presentation === 'root') {
      entry.presentation = 'root';
      this.entries = [entry];
      entry.pushed = opts.history === 'push';
      if (opts.history === 'push')
        this.deps.history.pushState(this.stateFor(1), '', this.url(route));
      this.changed();
    } else {
      entry.presentation =
        presentation === 'full_screen'
          ? 'full_screen'
          : presentation === 'sheet'
            ? 'sheet'
            : 'push';
      if (opts.history === 'push') {
        this.push(entry);
      } else {
        this.entries.push(entry);
        this.changed();
      }
    }
    // Stale-while-revalidate: a cached screen is shown, then refreshed when it asks to be.
    if (cached && screen.refresh?.on_appear) void this.reload(entry);
  }

  private onAuthChange(signedIn: boolean, wasSignedIn: boolean): void {
    this.cache.clear();
    const signInEntry = this.entries.find((e) => e.afterSignIn !== undefined);
    if (signedIn && signInEntry) {
      const then = signInEntry.afterSignIn ?? null;
      const wasTop = signInEntry === this.top;
      this.entries = this.entries.filter((e) => e !== signInEntry);
      if (wasTop) this.replaceUrlWithTop();
      this.changed();
      if (then) void this.runThen(then);
    }
    if (!signedIn && wasSignedIn) {
      // Member screens make no sense signed out; the wall (and a public tile sheet) stay.
      this.entries = this.entries.filter((e) => e.kind === 'tile');
    }
    for (const entry of this.entries) void this.reload(entry);
    this.changed();
  }

  /** Runs an action that no screen sent. */
  run(action: Action): Promise<void> {
    return this.runThen(action);
  }

  private async runThen(action: Action): Promise<void> {
    await runAction(action, { host: this, scope: null, form: null, source: this });
  }
}
