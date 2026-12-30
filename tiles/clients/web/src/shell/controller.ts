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
  Stats,
  UnreadPoller,
  type Confirm,
  type IslandProps,
  type Screen,
  type Theme,
  type Toast,
  type Unread,
  webFetch,
} from '@ehsandar/bui';
import { ApiClient, CLIENT_ID, type Me, type SessionUser } from '../api';
import { withBase, scopedHistory, scopedLocation } from '../base-path';
import { authUrls, env, loadClientConfig, type ClientConfig } from '../config';
import { KEY_ZOOM_FACTOR } from '../grid/input';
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
import { Covers, type ReportCover } from './covers';
import { finalCrop, type Crop } from '../islands/media/crop';
import { cropBitmap, type Decoded } from '../islands/media/decode';
import { deviceDrafts } from './hang/draft';
import { HangFlow, type HangRules, type HangState } from './hang/flow';
import { cardTile, DIM_POINTED, isPriceOf, lightFor, newPictureTile, upTile } from './light';
import { setWelcomed, WELCOME_TICK_MS, WelcomeClock, welcomed } from './welcome-clock';
import {
  Navigator,
  shellSearch,
  tileKey,
  type Entry,
  type LocalScreens,
  type ShellUi,
  type WallPort,
} from './navigator';
import { ReportedPictures, reportedSheet, shownAnyway } from './reported';
import { Router, adminSite } from './router';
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

export type TabId = 'wall' | 'tiles' | 'wallet' | 'profile' | 'sign_in';

export const MY_TILES_ROUTE = '/me/tiles';
/** The store's coins screens, mounted in Baldosa by the gateway (ADR-0066). */
export const COINS_ROUTE = '/coins';
/** A free tile for a picture (`my_tiles::NEW_TILE_ROUTE` on the server), wherever the wall is. */
const NEW_TILE_ROUTE = '/new';
/** Messaging's inbox, mounted in Baldosa by the gateway (`messaging_inbox`, messaging/docs/messaging.md §8). */
export const INBOX_ROUTE = '/inbox';
export const PROFILE_ROUTE = '/me';
/** The CMS fragment of the card for someone new. */
const WELCOME_ROUTE = '/pages/blocks/welcome';

/** The tab a top-level screen belongs to. */
const TAB_OF_ROUTE: Readonly<Record<string, TabId>> = {
  [MY_TILES_ROUTE]: 'tiles',
  [COINS_ROUTE]: 'wallet',
  [INBOX_ROUTE]: 'profile',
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
  /** Coins, and whether a tile of theirs needs them; `null` while unknown. */
  readonly me: Me | null;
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
  readonly config: ClientConfig | null;
  /** Putting a picture on the wall, before the server's screens take over. */
  readonly hang: HangState;
  /** The device has no connection. */
  readonly offline: boolean;
  /** Greeting a visitor who has been looking for a while. */
  readonly welcome: boolean;
  /** The CMS's words for it, once they are here. */
  readonly welcomeWords: Screen | null;
}

/** The pointer stays this long on a card before the wall flies to its tile. */
const POINT_MS = 150;
const NO_FREE_TILE: Toast = {
  text: 'No free tile around here. Move the wall a little.',
  tone: 'neutral',
};

const NO_HANG: HangState = { step: null, tile: null, draft: null };

/** UI the controller cannot draw itself (the view owns the dialog). */
export interface ViewPorts {
  readonly confirm: (c: Confirm) => Promise<boolean>;
  readonly toast: (t: Toast) => void;
}

function sessionStorageOrNull(): Storage | null {
  try {
    return window.sessionStorage;
  } catch {
    return null;
  }
}

function localStorageOrNull(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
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
    me: null,
    unread: null,
    activeTab: 'wall',
    sheetOpen: false,
    sidePanelOpen: false,
    wide: true,
    error: null,
    canRetry: false,
    theme: DEFAULT_THEME,
    islands: {},
    config: null,
    hang: NO_HANG,
    welcome: false,
    welcomeWords: null,
    offline: typeof navigator !== 'undefined' && !navigator.onLine,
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
  hang: HangFlow | null = null;
  rules: HangRules = { minCropPx: 0, maxBytes: 0, titleMax: 0 };
  private api: ApiClient | null = null;
  private askingMe = false;
  private askMeAgain = false;
  private welcomeTimer: ReturnType<typeof setInterval> | null = null;
  /** The tile the wall was last lit for, the draft it shows, and the tile last celebrated (as text). */
  private litFor = '';
  private shownDraft: Blob | null = null;
  private celebrated = '';
  /** What the wall shows of a picture that is being framed, and whether it is drawing one now. */
  private framing: { readonly image: Decoded; readonly crop: Crop } | null = null;
  private redrawing = false;
  /** The tile of the card that is pointed at. */
  private pointed: Tile | null = null;
  private pointing: ReturnType<typeof setTimeout> | null = null;
  /** The last price shown was the draft's: "You're on the wall" is about it. */
  private upIsDraft = false;
  private stats: Stats | null = null;
  /** What hangs on the tile that was opened last. */
  private opened: string | null = null;
  /** The tile a link opened, until something else is looked at. */
  private linked: Tile | null = null;
  private readonly reported = new ReportedPictures(localStorageOrNull());
  private readonly covers = new Covers((insets) => this.wall?.setInsets(insets));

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

  /** Sheets and panels say what they cover. */
  readonly reportCover: ReportCover = (name, insets) => {
    this.covers.report(name, insets);
  };

  // --- Life cycle ---------------------------------------------------------------------------------

  /** Starts (or restarts, "Try again") on `canvas`. */
  async boot(canvas: HTMLCanvasElement): Promise<void> {
    this.teardown();
    this.canvas = canvas;
    this.showError(null);
    window.addEventListener('online', this.handleConnection);
    window.addEventListener('offline', this.handleConnection);
    window.addEventListener('pageshow', this.handlePageShow);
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
    this.set({ config });
    if (!fixture) {
      this.stats = new Stats({ fetchFn, storage: sessionStorageOrNull() });
      this.stats.recordOnce('tiles.wall_opened');
    }
    this.setUpScreens(config, fetchFn, apiBase, local, fakeMedia);

    const result = Wall.create({
      canvas,
      config,
      fetchFn,
      isHidden: this.reported.has,
      onSelect: (selection, byUser) => {
        this.handleSelect(selection, byUser);
      },
      onTap: () => {
        if (this.snapshot.welcome) {
          this.closeWelcome();
          return true;
        }
        if (this.hang?.current.step) {
          // Something is being decided: a tap beside it does not throw that away, unless it is only the offer.
          if (this.hang.current.step.at !== 'free') return true;
          if (this.snapshot.wide) return false;
          this.hang.close();
          return true;
        }
        return tapBesideSheet(this.snapshot.wide, this.navigator);
      },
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
    this.light();
    this.startWelcomeClock(wall);
    await wall.start();
    if (this.benchFrames > 0) void this.runBenchmark();
  }

  retry(): void {
    if (this.canvas) void this.boot(this.canvas);
  }

  /** Asks again for what is new, and keeps the wall that is there. */
  refresh(): void {
    this.handleConnection();
    if (this.snapshot.offline) return;
    void this.wall?.refreshWorld();
    void this.refreshMe();
  }

  /** "Throw it away" on the draft, once they are sure. */
  async throwAway(): Promise<void> {
    const sure = await this.ports.confirm({
      title: 'Throw this picture away?',
      message: 'It has not been on the wall. It is only taken off this device.',
      confirm_label: 'Throw it away',
      cancel_label: 'Keep it',
      destructive: true,
    });
    if (sure) await this.hang?.forget();
  }

  teardown(): void {
    this.abort?.abort();
    this.abort = null;
    if (this.welcomeTimer !== null) clearInterval(this.welcomeTimer);
    this.welcomeTimer = null;
    this.hang?.close();
    this.hang = null;
    this.litFor = '';
    this.shownDraft = null;
    this.framing = null;
    this.pointed = null;
    if (this.pointing !== null) clearTimeout(this.pointing);
    this.pointing = null;
    this.unreadPoller?.stop();
    this.unreadPoller = null;
    this.stats?.dispose();
    this.stats = null;
    window.removeEventListener('online', this.handleConnection);
    window.removeEventListener('offline', this.handleConnection);
    window.removeEventListener('pageshow', this.handlePageShow);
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
    this.api = api;
    this.setUpHang(config, api, auth, fakeMedia);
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
      installed: () => window.matchMedia('(display-mode: standalone)').matches,
      leaveToSignIn: (route) => {
        location.assign(signInHref(authUrls(config).signInUrl, withBase(route)));
      },
      ...(local ? { local } : {}),
      takeRoute: (route) => this.takeRoute(route),
      leaveFor: (route) => {
        const site = adminSite(route);
        // From the address bar, it would come straight back here with Back.
        if (site && location.pathname === withBase(route)) location.replace(site);
        else if (site) location.assign(site);
        return site !== null;
      },
      loadTile: async (tile) => {
        const wall = this.wall;
        const info = wall ? await wall.tileAt(tile, TILE_CHUNK_WAIT_MS) : null;
        if (info === undefined) throw new Error('The tile could not be loaded.');
        this.opened = info?.listing ?? null;
        if (info) this.stats?.recordOnce('tiles.tile_opened', { listing_id: info.listing });
        if (info && this.reported.has(info.listing))
          return reportedSheet(tile.x, tile.y, info.listing);
        const linked = this.linked?.x === tile.x && this.linked.y === tile.y;
        const beside = linked && !auth.signedIn ? wall?.findFree(tile, { maxSteps: 1 }) : null;
        return loadTileSheet(
          {
            x: tile.x,
            y: tile.y,
            tile: info,
            taken: wall?.isTaken(tile) ?? false,
            beside: beside ?? null,
          },
          {
            api,
            fetchFn,
            cdnBaseUrl: config.cdn_base_url,
            major: buiMajor(wall?.buiBaseline),
            imagePx: config.limits.images.variant_sizes_px.at(-1) ?? 0,
            shareUrl: location.origin + withBase(formatDeepLink(tile.x, tile.y, null)),
          },
        );
      },
      onDone: (action, values) => {
        const listing = values.listing_id;
        if (action !== 'listing.report' || typeof listing !== 'string') return;
        this.reported.add(listing);
        this.wall?.requestFrame();
      },
      onChange: () => {
        this.syncStack();
        // Screens changed (opened an item, archived some): ask again; a 304 when nothing did.
        if (!navigator.busy) {
          void this.unreadPoller?.refresh();
          void this.refreshMe();
        }
      },
    });
    this.navigator = navigator;
    auth.subscribe((state, previous) => {
      // Signed out here: what they were about to put up is not for the next person at this browser.
      if (!state && previous) {
        this.hang?.close();
        void this.hang?.forget();
      }
      this.set({ user: state ?? null, authKnown: state !== undefined, me: null });
      void this.refreshMe();
      void this.hang?.resume();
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
    // The draft first: whoever is back from signing in goes on with it.
    void (this.hang?.restore() ?? Promise.resolve()).finally(() => auth.refresh());

    const storage = localStorageOrNull();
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
    this.light();
    const path = top?.route.split('?')[0] ?? '';
    const activeTab = TAB_OF_ROUTE[path] ?? (top ? this.snapshot.activeTab : 'wall');
    const wide = this.wideQuery?.matches ?? true;
    const hanging = this.hang?.current.step != null;
    const floating =
      hanging ||
      (top !== null && top.presentation !== 'root' && top.presentation !== 'full_screen');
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
    // Out of putting up a picture; what is framed waits as a draft.
    this.hang?.close();
    if (route === null) {
      nav.closeAll();
      return;
    }
    if (nav.top?.route.split('?')[0] === route) return;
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
        if (url.startsWith('https:')) {
          if (this.opened && this.navigator?.top?.kind === 'tile')
            this.stats?.recordOnce('tiles.link_followed', { listing_id: this.opened });
          window.open(url, '_blank', 'noopener,noreferrer');
        } else location.assign(url); // mailto:, tel: → the system handler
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

  /** A new picture starts on the device (ADR-0063), wherever a screen asks for one. */
  private takeRoute(route: string): boolean {
    if (route === NEW_TILE_ROUTE) {
      this.startHanging();
      return true;
    }
    const anyway = shownAnyway(route);
    if (anyway) {
      void this.showAnyway(anyway);
      return true;
    }
    const tile = newPictureTile(route);
    if (!tile || !this.hang) return false;
    this.navigator?.closeAll();
    this.wall?.select(null, false);
    return this.hang.start(tile);
  }

  /** "Show it anyway" on a picture they reported. */
  private async showAnyway(tile: Tile): Promise<void> {
    const info = await this.wall?.tileAt(tile, TILE_CHUNK_WAIT_MS);
    if (info) this.reported.forget(info.listing);
    this.wall?.requestFrame();
    this.navigator?.invalidate([tileKey(tile)]);
  }

  /** Whoever has saved pictures chooses among them first, and has no draft to finish. */
  private chooseSaved(tile: Tile | null): boolean {
    if (!this.snapshot.me?.saved_pictures || this.hang?.current.draft) return false;
    const at = tile ?? this.wall?.findFree(null) ?? null;
    if (!at) return false;
    void this.navigator?.navigate(`/rent/${at.x}/${at.y}`, null);
    return true;
  }

  /** Puts a picture on `tile`, or on a free one nearby; says so when there is none. */
  startHanging(tile: Tile | null = null): void {
    this.closeWelcome();
    this.navigator?.closeAll();
    this.wall?.select(null, false);
    if (this.chooseSaved(tile)) return;
    if (!this.hang?.start(tile)) this.ports.toast(NO_FREE_TILE);
  }

  carryOn(): void {
    this.navigator?.closeAll();
    this.wall?.select(null, false);
    this.hang?.carryOn();
  }

  private setUpHang(
    config: ClientConfig,
    api: ApiClient,
    auth: AuthController,
    fakeMedia: { api: MediaApi; put: PutFn } | null,
  ): void {
    this.rules = {
      minCropPx: config.limits.images.min_crop_px,
      maxBytes: config.limits.images.max_original_bytes,
      titleMax: config.limits.text.title_max,
    };
    this.hang = new HangFlow({
      drafts: deviceDrafts(),
      media: { api: fakeMedia?.api ?? httpMediaApi(api), put: fakeMedia?.put ?? xhrPut() },
      rules: this.rules,
      user: () => auth.user?.id ?? null,
      signIn: (method) => {
        location.assign(signInHref(authUrls(config).signInUrl, withBase('/'), method));
      },
      post: (action, body, key) => api.action(action, body, key),
      run: async (action) => {
        await this.navigator?.run(action);
      },
      isFree: (tile) => this.wall?.isFree(tile) ?? null,
      findFree: (from, skip) => this.wall?.findFree(from, { skip }) ?? null,
      oneStep: () => this.wideQuery?.matches ?? false,
      onChange: (hang) => {
        if (hang.step?.at === 'frame') this.stats?.recordOnce('tiles.picture_chosen');
        this.set({ hang });
        this.syncStack();
      },
    });
  }

  /** Lights the tile everything is about, and shows the draft on it. */
  private light(): void {
    const wall = this.wall;
    const hang = this.hang?.current ?? NO_HANG;
    if (!wall) return;
    const route = this.navigator?.top?.route ?? null;
    const up = upTile(route);
    if (!up) this.upIsDraft = isPriceOf(route, hang.draft);
    const oneStep = this.wideQuery?.matches ?? false;
    const framing = hang.step?.at === 'frame' && oneStep ? hang.step : null;
    if (framing) {
      this.shownDraft = null;
      this.followFrame(framing);
    } else if (hang.draft && hang.draft.picture !== this.shownDraft) {
      const { picture } = hang.draft;
      this.shownDraft = picture;
      const image = () =>
        createImageBitmap(picture, {
          resizeWidth: wall.draftPx,
          resizeHeight: wall.draftPx,
          resizeQuality: 'high',
        });
      // Straight from its frame the wall shows it already.
      if (this.framing) void wall.redrawDraft(image);
      else wall.setDraft(image);
    } else if (!hang.draft && !up && (this.shownDraft || this.framing)) {
      this.shownDraft = null;
      wall.setDraft(null);
    }
    if (!framing) this.framing = null;
    if (!route || hang.step) this.pointed = null;
    const light =
      lightFor(hang, route, (t) => wall.isFree(t), this.upIsDraft, oneStep) ??
      (this.pointed ? { tile: this.pointed, dim: DIM_POINTED, raised: true } : null);
    wall.setSpotlight(light);
    const tile = light ? `${light.tile.x},${light.tile.y}` : '';
    if (light && tile !== this.litFor) wall.show(light.tile);
    this.litFor = tile;
    if (up && this.celebrated !== tile) {
      this.celebrated = tile;
      wall.celebrate();
      if (this.upIsDraft) {
        wall.keepUp(up);
        void this.hang?.forget();
      }
    } else if (!up) {
      this.celebrated = '';
    }
  }

  /** The tile on the wall follows the picture in the panel, one drawing at a time. */
  private followFrame(now: { readonly image: Decoded; readonly crop: Crop }): void {
    if (this.framing?.image === now.image && this.framing.crop === now.crop) return;
    // Another picture altogether: not the old one until the new one is there.
    if (this.framing?.image !== now.image) this.wall?.setDraft(null);
    this.framing = { image: now.image, crop: now.crop };
    if (!this.redrawing) void this.redraw();
  }

  private async redraw(): Promise<void> {
    this.redrawing = true;
    try {
      for (let drawn = null; this.framing && this.framing !== drawn;) {
        drawn = this.framing;
        const { wall } = this;
        const { image } = drawn;
        const crop = finalCrop(drawn.crop, image, this.rules.minCropPx);
        await wall?.redrawDraft(() => cropBitmap(image, crop, wall.draftPx));
      }
    } finally {
      this.redrawing = false;
    }
  }

  /** The pointer is on something in the panel that leads to `route` (`null`: on nothing). */
  pointAt(route: string | null): void {
    const own = this.navigator?.top?.route.split('?')[0] === MY_TILES_ROUTE;
    const tile = own && this.snapshot.wide ? cardTile(route) : null;
    if (this.pointing !== null) clearTimeout(this.pointing);
    this.pointing = null;
    if (tile?.x === this.pointed?.x && tile?.y === this.pointed?.y) return;
    // Not every card the pointer passes on its way.
    this.pointing = setTimeout(() => {
      this.pointing = null;
      this.pointed = tile;
      this.light();
    }, POINT_MS);
  }

  /** A picture dropped on the window: it goes on the free tile under it, or on one nearby. */
  dropPicture(file: File, x: number, y: number): void {
    const { step, tile } = this.hang?.current ?? NO_HANG;
    if (!this.hang || step?.at === 'sign_in' || step?.at === 'sending') return;
    this.closeWelcome();
    if (!step || !tile || step.at === 'free') {
      this.navigator?.closeAll();
      this.wall?.select(null, false);
      const under = this.wall?.tileUnder(x, y) ?? null;
      const free = under && this.wall?.isFree(under) === true ? under : null;
      if (!this.hang.start(free ?? tile ?? this.wall?.findFree(under) ?? null)) {
        this.ports.toast(NO_FREE_TILE);
        return;
      }
    }
    void this.hang.choose(file);
  }

  /** The buttons at the wall's corner. */
  zoomIn(): void {
    this.wall?.zoomBy(KEY_ZOOM_FACTOR);
  }

  zoomOut(): void {
    this.wall?.zoomBy(1 / KEY_ZOOM_FACTOR);
  }

  /** One question at a time, and one more when something changed meanwhile: the last answer is the newest. */
  private async refreshMe(): Promise<void> {
    if (this.askingMe) {
      this.askMeAgain = true;
      return;
    }
    this.askingMe = true;
    const again = () => this.askMeAgain;
    try {
      do {
        this.askMeAgain = false;
        const { api } = this;
        const user = this.snapshot.user?.id;
        if (!api || user === undefined) return;
        try {
          const me = await api.me();
          if (this.api === api && this.snapshot.user?.id === user) this.set({ me });
        } catch (err) {
          console.warn('tiles: the balance could not be read', err);
        }
      } while (again());
    } finally {
      this.askingMe = false;
    }
  }

  // --- Greeting ------------------------------------------------------------------------------------

  private startWelcomeClock(wall: Wall): void {
    if (welcomed(localStorageOrNull())) return;
    const clock = new WelcomeClock();
    void this.api?.screen(WELCOME_ROUTE).then(
      (res) => {
        if (res.kind === 'screen') this.set({ welcomeWords: res.screen });
      },
      // The card has words of its own.
      () => undefined,
    );
    this.welcomeTimer = setInterval(() => {
      const { authKnown, user, entries, hang, error } = this.snapshot;
      const bare =
        authKnown && !user && entries.length === 0 && !hang.step && !hang.draft && error === null;
      const due = clock.tick(WELCOME_TICK_MS, {
        bare: bare && document.visibilityState === 'visible',
        loaded: wall.settled,
        dragging: wall.dragging,
      });
      if (!due) return;
      if (this.welcomeTimer !== null) clearInterval(this.welcomeTimer);
      this.welcomeTimer = null;
      this.set({ welcome: true });
    }, WELCOME_TICK_MS);
  }

  /** For good: it is not shown on this device again. */
  closeWelcome(): void {
    setWelcomed(localStorageOrNull());
    if (this.welcomeTimer !== null) clearInterval(this.welcomeTimer);
    this.welcomeTimer = null;
    if (this.snapshot.welcome) this.set({ welcome: false });
  }

  private handleSelect(selection: TileSelection | null, byUser: boolean): void {
    if (selection && this.wall?.isFree(selection) === true) {
      this.offer(selection, byUser);
      return;
    }
    if (selection) {
      this.hang?.close();
      this.closeWelcomeCard();
      this.linked = byUser ? null : { x: selection.x, y: selection.y };
    }
    this.navigator?.openTile(selection ? { x: selection.x, y: selection.y } : null);
    if (selection && this.wall?.isFree(selection) === null) void this.offerOnceKnown(selection);
    if (!byUser || !this.router) return;
    const zoom = this.wall?.zoomDp ?? null;
    if (selection) {
      this.router.selectTile(selection, zoom);
    } else {
      const centre = this.router.current()?.tile ?? this.centre;
      if (centre) this.router.clearSelection(centre, zoom);
    }
  }

  /** A link's tile may not be here yet: once it is, a free one is offered like any other. */
  private async offerOnceKnown(tile: Tile): Promise<void> {
    const wall = this.wall;
    await wall?.tileAt(tile, TILE_CHUNK_WAIT_MS);
    const now = wall?.selection;
    if (wall && wall === this.wall && now?.x === tile.x && now.y === tile.y && wall.isFree(tile))
      this.offer(tile, false);
  }

  /** A free tile was tapped, or a link leads to one. */
  private offer(tile: Tile, byUser: boolean): void {
    // Not a selection: the light on it is the flow's, which may move on to another tile.
    this.wall?.select(null, false);
    this.navigator?.openTile(null);
    if (byUser) this.router?.clearSelection(tile, this.wall?.zoomDp ?? null);
    this.closeWelcomeCard();
    const { step, draft } = this.hang?.current ?? NO_HANG;
    if (step && step.at !== 'free') return;
    if (draft && draft.leftAt !== null) return;
    if (this.chooseSaved(tile)) return;
    this.hang?.start(tile);
  }

  /** Something else came over the wall: the greeting goes, and does not come back. */
  private closeWelcomeCard(): void {
    if (this.snapshot.welcome) this.closeWelcome();
  }

  private readonly handleConnection = (): void => {
    this.set({ offline: !navigator.onLine });
  };

  /** Back from the sign-in page with the browser's Back button, to this very page. */
  private readonly handlePageShow = (e: PageTransitionEvent): void => {
    if (e.persisted) void this.hang?.cameBack();
  };

  private readonly handlePopState = (): void => {
    this.hang?.close();
    if (this.wall) this.applyRoute();
    else this.navigator?.syncFromLocation();
  };

  /** Escape closes the top screen (an open dialog handles its own Escape first). */
  private readonly handleKeydown = (e: KeyboardEvent): void => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    // Framing covers a phone's whole screen, but its Escape is the flow's own.
    if (
      document.querySelector(
        '[role="alertdialog"], [role="dialog"][aria-modal="true"]:not([data-step])',
      )
    )
      return;
    if (this.hang?.current.step) {
      e.preventDefault();
      this.hang.back();
      return;
    }
    const top = this.navigator?.top;
    if (!top || top.presentation === 'root') return;
    e.preventDefault();
    this.navigator?.dismiss();
  };

  private readonly handleWideChange = (): void => {
    this.set({ wide: this.wideQuery?.matches ?? true });
    this.pointed = null;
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
