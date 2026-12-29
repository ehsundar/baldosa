/**
 * The shell's wiring, without a view: loads `/v1/config`, creates the wall on the canvas, the API
 * client, auth, theme, islands and the navigator, keeps the URL in step (`/@x,y` deep links, screen
 * routes such as `/me`), and publishes a {@link ShellSnapshot} for the React view (`App.tsx`).
 *
 * Development and profiling:
 * - `?fixture=N` swaps the server for a synthetic N × N world (no API or bucket needed).
 * - `?bench=N` runs a scripted pan-and-zoom over N frames once the wall has loaded and logs the
 *   timings (also `window.__tilesBench`).
 * - `/dev/gallery` (development builds only) renders every BUI conformance fixture.
 */
import type { ComponentType } from 'react';
import {
  UnreadPoller,
  type Confirm,
  type IslandProps,
  type Theme,
  type Toast,
  type Unread,
  webFetch,
} from '@ehsandar/bui';
import { ApiClient, CLIENT_ID, type SessionUser } from '../api';
import { withBase, scopedHistory, scopedLocation } from '../base-path';
import { authUrls, env, loadClientConfig, type ClientConfig } from '../config';
import { formatDeepLink, parseDeepLinkPath } from '../grid/deeplink';
import { FIXTURE_API_BASE, FIXTURE_MAX_SIZE, FixtureWorld } from '../grid/fixture';
import type { Tile } from '../grid/math';
import { drawingBufferSize } from '../grid/view';
import { Wall, type TileSelection } from '../grid/wall';
import { ColourPicker } from '../islands/ColourPicker';
import { makeImageUpload } from '../islands/ImageUpload';
import { httpMediaApi, type MediaApi } from '../islands/media/api';
import { xhrPut, type PutFn } from '../islands/media/put';
import { makeSignIn, signInHref } from '../islands/SignIn';
import { TilePreview } from '../islands/TilePreview';
import { AuthController } from './auth';
import {
  Navigator,
  shellSearch,
  type Entry,
  type LocalScreens,
  type ShellUi,
  type WallPort,
} from './navigator';
import { Router } from './router';
import { DEFAULT_THEME, storeTheme, storedTheme } from './theme';
import { buiMajor, loadTileSheet } from './tile-sheet';

/** `location` and `history` as the shell sees them: paths inside the app, without `/tiles`. */
const appLocation = scopedLocation(location);
const appHistory = scopedHistory(history);

/** Whether the address bar shows the wall (`/` or a `/@x,y` deep link) rather than a screen. */
export function onWallUrl(path: string = appLocation.pathname): boolean {
  return path === '/' || parseDeepLinkPath(path) !== null;
}

/** On a phone a tap beside an open sheet closes it, and does nothing else: whether this one did. */
export function tapBesideSheet(
  wide: boolean,
  nav: Pick<Navigator, 'top' | 'closeAll'> | null,
): boolean {
  if (wide || !nav?.top) return false;
  nav.closeAll();
  return true;
}

/** How long the tile sheet waits for the tile's chunk before showing an error. */
export const TILE_CHUNK_WAIT_MS = 8000;

/** Width from which screens open in a side panel instead of a bottom sheet (docs/12 §4.1). */
export const SIDE_PANEL_MIN_WIDTH_PX = 900;

/** Islands this client implements, in `Baldosa-Islands` order. */
export const IMPLEMENTED_ISLANDS = [
  'sign_in',
  'tile_preview',
  'image_upload',
  'colour_picker',
] as const;

export type TabId = 'wall' | 'tiles' | 'wallet' | 'inbox' | 'profile' | 'sign_in';

export const MY_TILES_ROUTE = '/me/tiles';
export const WALLET_ROUTE = '/wallet';
/** Messaging's inbox, mounted in Baldosa by the gateway (`messaging_inbox`, messaging/docs/messaging.md §8). */
export const INBOX_ROUTE = '/inbox';
export const PROFILE_ROUTE = '/me';

/** The tab a top-level screen belongs to. */
const TAB_OF_ROUTE: Readonly<Record<string, TabId>> = {
  [MY_TILES_ROUTE]: 'tiles',
  [WALLET_ROUTE]: 'wallet',
  [INBOX_ROUTE]: 'inbox',
  [PROFILE_ROUTE]: 'profile',
  '/sign-in': 'sign_in',
};

export type Islands = Readonly<Record<string, ComponentType<IslandProps<never>>>>;

/** What the view draws. */
export interface ShellSnapshot {
  readonly ready: boolean;
  readonly entries: readonly Entry[];
  readonly busy: boolean;
  readonly user: SessionUser | null;
  readonly authKnown: boolean;
  /** The inbox's unread count for the dock; `null` while unknown or when Baldosa has no inbox mount. */
  readonly unread: Unread;
  readonly activeTab: TabId;
  /** A bottom sheet covers the bottom of the screen: the dock steps aside. */
  readonly sheetOpen: boolean;
  /** The side panel is open: the dock centres in the space left of it. */
  readonly sidePanelOpen: boolean;
  readonly wide: boolean;
  readonly error: string | null;
  readonly canRetry: boolean;
  readonly theme: Theme;
  readonly islands: Islands;
}

/** UI the controller cannot draw itself (the view owns the dialog). */
export interface ViewPorts {
  readonly confirm: (c: Confirm) => Promise<boolean>;
  readonly toast: (t: Toast) => void;
}

/** A function call, so TypeScript does not narrow `aborted` across `await`s. */
function isAborted(abort: AbortController): boolean {
  return abort.signal.aborted;
}

export class ShellController {
  private snapshot: ShellSnapshot = {
    ready: false,
    entries: [],
    busy: false,
    user: null,
    authKnown: false,
    unread: null,
    activeTab: 'wall',
    sheetOpen: false,
    sidePanelOpen: false,
    wide: true,
    error: null,
    canRetry: false,
    theme: DEFAULT_THEME,
    islands: {},
  };
  private readonly listeners = new Set<() => void>();
  private canvas: HTMLCanvasElement | null = null;
  private wall: Wall | null = null;
  private router: Router | null = null;
  navigator: Navigator | null = null;
  private unreadPoller: UnreadPoller | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private dprQuery: MediaQueryList | null = null;
  private wideQuery: MediaQueryList | null = null;
  private cssSize = { width: 0, height: 0 };
  private devicePixels: { width: number; height: number } | undefined;
  private benchFrames = 0;
  private abort: AbortController | null = null;
  private centre: Tile | null = null;

  constructor(private readonly ports: ViewPorts) {}

  // --- Snapshot for React (useSyncExternalStore) --------------------------------------------------

  readonly subscribe = (fn: () => void): (() => void) => {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  };

  readonly getSnapshot = (): ShellSnapshot => this.snapshot;

  private set(patch: Partial<ShellSnapshot>): void {
    this.snapshot = { ...this.snapshot, ...patch };
    for (const fn of [...this.listeners]) fn();
  }

  // --- Life cycle ---------------------------------------------------------------------------------

  /** Starts (or restarts, "Try again") on `canvas`. */
  async boot(canvas: HTMLCanvasElement): Promise<void> {
    this.teardown();
    this.canvas = canvas;
    this.showError(null);
    window.addEventListener('keydown', this.handleKeydown);
    const params = new URLSearchParams(location.search);
    const frames = Math.floor(Number(params.get('bench') ?? '0'));
    this.benchFrames = Number.isFinite(frames) && frames > 0 ? frames : 0;

    // Fixture mode serves a synthetic world through a fake fetch; otherwise the real network.
    const fixtureSize = Math.floor(Number(params.get('fixture') ?? '0'));
    const fixture =
      Number.isFinite(fixtureSize) && fixtureSize >= 1
        ? new FixtureWorld(Math.min(fixtureSize, FIXTURE_MAX_SIZE))
        : null;
    const fetchFn: typeof fetch = fixture ? fixture.fetch() : webFetch;
    const apiBase = fixture ? FIXTURE_API_BASE : env.apiBaseUrl;

    const abort = new AbortController();
    this.abort = abort;
    let config: ClientConfig;
    try {
      config = await loadClientConfig(fetchFn, apiBase, abort.signal);
    } catch (err) {
      if (abort.signal.aborted) return;
      console.warn('tiles: /v1/config failed', err);
      this.showError(
        'Baldosa could not reach its server. Check your connection and try again.',
        true,
      );
      return;
    }
    if (abort.signal.aborted) return;

    const local = import.meta.env.DEV ? (await import('../dev/gallery')).gallery : undefined;
    // Fixture mode has no media endpoints or bucket: uploads go to an in-browser stand-in.
    const fakeMedia = fixture ? new (await import('../dev/fake-media')).FakeMedia() : null;
    if (isAborted(abort)) return;
    this.setUpScreens(config, fetchFn, apiBase, local, fakeMedia);

    const result = Wall.create({
      canvas,
      config,
      fetchFn,
      onSelect: (selection, byUser) => {
        this.handleSelect(selection, byUser);
      },
      onTap: () => tapBesideSheet(this.snapshot.wide, this.navigator),
      onViewChange: (centre, zoomDp) => {
        this.centre = centre;
        // Only a wall address follows the view: a screen's URL (also while it is still loading after a
        // reload or deep link) stays as it is.
        if (!this.wall?.selection && !this.navigator?.hasScreens && onWallUrl()) {
          this.router?.viewChanged(centre, zoomDp);
        }
      },
      onStatus: (message) => {
        this.showError(message);
      },
    });
    this.router = new Router({ location: appLocation, history: appHistory });
    window.addEventListener('popstate', this.handlePopState);
    if (!result.ok) {
      this.showError(`The wall needs WebGL2 to draw. ${result.reason}`);
      this.navigator?.syncFromLocation();
      return;
    }
    const wall = result.wall;
    this.wall = wall;
    this.navigator?.setWall(this.wallPort(wall));
    this.applyRoute();
    this.observeSize(canvas);
    this.watchDevicePixelRatio();
    await wall.start();
    if (this.benchFrames > 0) void this.runBenchmark();
  }

  retry(): void {
    if (this.canvas) void this.boot(this.canvas);
  }

  teardown(): void {
    this.abort?.abort();
    this.abort = null;
    this.unreadPoller?.stop();
    this.unreadPoller = null;
    window.removeEventListener('keydown', this.handleKeydown);
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.dprQuery?.removeEventListener('change', this.handleDprChange);
    this.dprQuery = null;
    this.wideQuery?.removeEventListener('change', this.handleWideChange);
    this.wideQuery = null;
    window.removeEventListener('popstate', this.handlePopState);
    this.router?.dispose();
    this.router = null;
    this.wall?.dispose();
    this.wall = null;
    this.navigator = null;
  }

  /** API client, auth, theme, islands and the navigator (screens work even without WebGL2). */
  private setUpScreens(
    config: ClientConfig,
    fetchFn: typeof fetch,
    apiBase: string,
    local: LocalScreens | undefined,
    fakeMedia: { api: MediaApi; put: PutFn } | null,
  ): void {
    const api = new ApiClient({ apiBaseUrl: apiBase, fetchFn, islands: IMPLEMENTED_ISLANDS });
    const auth = new AuthController(api, authUrls(config).signOutUrl, fetchFn);
    const images = config.limits.images;
    const islands: Islands = {
      sign_in: makeSignIn({
        signInUrl: authUrls(config).signInUrl,
        returnTo: () => withBase(this.navigator?.signInReturnRoute() ?? '/'),
      }),
      tile_preview: TilePreview,
      image_upload: makeImageUpload({
        media: fakeMedia?.api ?? httpMediaApi(api),
        put: fakeMedia?.put ?? xhrPut(),
        cdnBaseUrl: config.cdn_base_url,
        variantSizes: images.variant_sizes_px,
        maxSidePx: images.max_original_side_px,
        maxMegapixels: images.max_original_megapixels,
      }),
      colour_picker: ColourPicker,
    } as Islands;
    const navigator = new Navigator({
      api,
      auth,
      history: appHistory,
      location: appLocation,
      ui: this.shellUi(),
      leaveToSignIn: (route) => {
        location.assign(signInHref(authUrls(config).signInUrl, withBase(route)));
      },
      ...(local ? { local } : {}),
      loadTile: async (tile) => {
        const wall = this.wall;
        const info = wall ? await wall.tileAt(tile, TILE_CHUNK_WAIT_MS) : null;
        if (info === undefined) throw new Error('The tile could not be loaded.');
        return loadTileSheet(
          { x: tile.x, y: tile.y, tile: info, taken: wall?.isTaken(tile) ?? false },
          {
            api,
            fetchFn,
            cdnBaseUrl: config.cdn_base_url,
            major: buiMajor(wall?.buiBaseline),
            signedIn: auth.signedIn,
            imagePx: config.limits.images.variant_sizes_px.at(-1) ?? 0,
          },
        );
      },
      onChange: () => {
        this.syncStack();
        // Screens changed (opened an item, archived some): ask again; a 304 when nothing did.
        if (!navigator.busy) void this.unreadPoller?.refresh();
      },
    });
    this.navigator = navigator;
    auth.subscribe((state) => {
      this.set({ user: state ?? null, authKnown: state !== undefined });
      this.unreadPoller?.stop();
      this.unreadPoller = null;
      if (state) {
        this.unreadPoller = new UnreadPoller({
          apiBaseUrl: apiBase,
          clientId: CLIENT_ID,
          fetchFn,
          onChange: (unread) => {
            this.set({ unread });
          },
        });
        this.unreadPoller.start();
      } else if (this.snapshot.unread !== null) {
        this.set({ unread: null });
      }
    });
    void auth.refresh();

    const storage = (() => {
      try {
        return window.localStorage;
      } catch {
        return null;
      }
    })();
    this.set({ theme: storedTheme(storage) ?? DEFAULT_THEME, islands, ready: true });
    void api
      .theme()
      .then((theme) => {
        const shown = this.snapshot.theme;
        if (theme.version !== shown.version || shown === DEFAULT_THEME) {
          storeTheme(storage, theme);
          this.set({ theme });
        }
      })
      .catch((err: unknown) => {
        console.warn('tiles: theme failed', err);
      });

    this.wideQuery = matchMedia(`(min-width: ${SIDE_PANEL_MIN_WIDTH_PX}px)`);
    this.wideQuery.addEventListener('change', this.handleWideChange);
    this.handleWideChange();
  }

  /** The stack, and which tab is current and whether a sheet or side panel is in the dock's way. */
  private syncStack(): void {
    const nav = this.navigator;
    if (!nav) return;
    const top = nav.top;
    const path = top?.route.split('?')[0] ?? '';
    const activeTab = TAB_OF_ROUTE[path] ?? (top ? this.snapshot.activeTab : 'wall');
    const wide = this.wideQuery?.matches ?? true;
    const floating =
      top !== null && top.presentation !== 'root' && top.presentation !== 'full_screen';
    this.set({
      entries: nav.stack.map((e) => ({ ...e })),
      busy: nav.busy,
      activeTab,
      wide,
      sheetOpen: floating && !wide,
      sidePanelOpen: floating && wide,
    });
  }

  /** Opens a tab's screen as the only screen (the wall tab closes everything). */
  openTab(route: string | null): void {
    const nav = this.navigator;
    if (!nav) return;
    if (route === null) {
      nav.closeAll();
      return;
    }
    if (nav.top?.route === route) return;
    nav.closeAll();
    void nav.navigate(route, null);
  }

  private shellUi(): ShellUi {
    const copy = async (text: string): Promise<boolean> => {
      try {
        await window.navigator.clipboard.writeText(text);
        return true;
      } catch {
        return false;
      }
    };
    return {
      toast: (t) => {
        this.ports.toast(t);
      },
      confirm: (c) => this.ports.confirm(c),
      openUrl: (url: string) => {
        if (url.startsWith('https:')) window.open(url, '_blank', 'noopener,noreferrer');
        else location.assign(url); // mailto:, tel: → the system handler
      },
      share: async (url: string, text: string | null) => {
        const data: ShareData = { url, ...(text ? { text } : {}) };
        if (typeof window.navigator.share === 'function') {
          try {
            await window.navigator.share(data);
            return;
          } catch (err) {
            if (err instanceof DOMException && err.name === 'AbortError') return;
          }
        }
        this.ports.toast(
          (await copy(url))
            ? { text: 'Link copied.', tone: 'neutral' }
            : { text: url, tone: 'neutral' },
        );
      },
      copy,
    };
  }

  private wallPort(wall: Wall): WallPort {
    return {
      goTo: (tile) => {
        wall.goTo(tile, true, this.cssSize.width > 0 && wall.bounds !== null);
        const sel = wall.selection;
        if (sel) {
          this.router?.selectTile(sel, wall.zoomDp);
          this.navigator?.openTile(sel);
        }
      },
      deselect: () => {
        wall.select(null, true);
      },
      focus: (tile, zoom) => {
        wall.select(null, false);
        wall.focus(tile, zoom);
      },
      published: (versions) => {
        wall.applyPublished(versions);
      },
      refreshChunks: () => void wall.refreshWorld(),
      homeUrl: () => {
        const c = this.centre ?? wall.selection;
        return (c ? formatDeepLink(c.x, c.y, wall.zoomDp) : '/') + shellSearch(appLocation.search);
      },
    };
  }

  /** Applies a wall URL (`/@x,y` or `/`); screen routes leave the wall as it is. */
  private applyRoute(): void {
    const wall = this.wall;
    if (!wall) return;
    const route = this.router?.current();
    if (route) {
      wall.goTo(
        route.tile,
        route.kind === 'tile',
        this.cssSize.width > 0 && wall.bounds !== null,
        route.zoom,
      );
      if (route.kind === 'view') wall.select(null, false);
    } else if (appLocation.pathname === '/') {
      wall.select(null, false);
    }
    this.navigator?.syncFromLocation();
  }

  private handleSelect(selection: TileSelection | null, byUser: boolean): void {
    this.navigator?.openTile(selection ? { x: selection.x, y: selection.y } : null);
    if (!byUser || !this.router) return;
    const zoom = this.wall?.zoomDp ?? null;
    if (selection) {
      this.router.selectTile(selection, zoom);
    } else {
      const centre = this.router.current()?.tile ?? this.centre;
      if (centre) this.router.clearSelection(centre, zoom);
    }
  }

  private readonly handlePopState = (): void => {
    if (this.wall) this.applyRoute();
    else this.navigator?.syncFromLocation();
  };

  /** Escape closes the top screen (an open dialog handles its own Escape first). */
  private readonly handleKeydown = (e: KeyboardEvent): void => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    if (document.querySelector('[role="alertdialog"], [role="dialog"][aria-modal="true"]')) return;
    const top = this.navigator?.top;
    if (!top || top.presentation === 'root') return;
    e.preventDefault();
    this.navigator?.dismiss();
  };

  private readonly handleWideChange = (): void => {
    this.set({ wide: this.wideQuery?.matches ?? true });
    this.syncStack();
  };

  private observeSize(canvas: HTMLCanvasElement): void {
    this.resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const box = entry.contentBoxSize[0];
        this.cssSize = box
          ? { width: box.inlineSize, height: box.blockSize }
          : { width: entry.contentRect.width, height: entry.contentRect.height };
        // Typed as always present, but Safari does not implement it.
        const dpBoxes = entry.devicePixelContentBoxSize as
          ResizeObserverEntry['devicePixelContentBoxSize'] | undefined;
        const dp = dpBoxes?.[0];
        this.devicePixels = dp ? { width: dp.inlineSize, height: dp.blockSize } : undefined;
      }
      this.applySize();
    });
    try {
      // Exact physical pixel size where supported (Chromium, Firefox).
      this.resizeObserver.observe(canvas, { box: 'device-pixel-content-box' });
    } catch {
      this.resizeObserver.observe(canvas);
    }
  }

  /** `ResizeObserver` does not fire on every DPR change (e.g. moving between screens). */
  private watchDevicePixelRatio(): void {
    this.dprQuery?.removeEventListener('change', this.handleDprChange);
    this.dprQuery = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
    this.dprQuery.addEventListener('change', this.handleDprChange);
  }

  private readonly handleDprChange = (): void => {
    this.devicePixels = undefined;
    this.applySize();
    this.watchDevicePixelRatio();
  };

  private applySize(): void {
    const wall = this.wall;
    if (!wall) return;
    const dpr = window.devicePixelRatio || 1;
    const { width, height } = this.cssSize;
    if (!(width > 0 && height > 0)) return;
    const buffer = drawingBufferSize(width, height, dpr, this.devicePixels);
    wall.setSize(width, height, dpr, buffer.width, buffer.height);
  }

  private async runBenchmark(): Promise<void> {
    const wall = this.wall;
    const frames = this.benchFrames;
    this.benchFrames = 0;
    if (!wall) return;
    // Let the first view load so the run starts from a realistic, populated state.
    await wall.idle(10_000);
    const summary = await wall.benchmark(frames);
    const report = { ...summary, path: appLocation.pathname, fixture: location.search };
    (window as unknown as { __tilesBench?: unknown }).__tilesBench = report;
    console.info('tiles bench', JSON.stringify(report));
  }

  private showError(message: string | null, canRetry = false): void {
    this.set({ error: message, canRetry });
  }
}

/** Shareable URL of a tile. */
export function tileUrl(origin: string, x: number, y: number): string {
  return `${origin}${formatDeepLink(x, y)}`;
}
