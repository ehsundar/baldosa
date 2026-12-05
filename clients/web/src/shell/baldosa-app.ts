import { LitElement, css, html, nothing } from 'lit';
import { ApiClient } from '../bui/api';
import type { IslandRenderer, RenderContext } from '../bui/host';
import { initials } from '../bui/format';
import { iconSvg } from '../bui/icons';
import { allowConfiguredCdn } from '../bui/values';
import { buttonVariants, ui } from '../ui';
import '../bui/index';
import { DEFAULT_THEME, applyTheme, storeTheme, storedTheme } from '../bui/theme';
import type { Confirm, Theme, Toast } from '../bui/types';
import { env, authUrls, loadClientConfig, type ClientConfig } from '../config';
import { FIXTURE_API_BASE, FIXTURE_MAX_SIZE, FixtureWorld } from '../grid/fixture';
import { formatDeepLink } from '../grid/deeplink';
import type { Tile } from '../grid/math';
import { drawingBufferSize } from '../grid/view';
import { Wall, type TileSelection } from '../grid/wall';
import { colourPickerIsland } from '../islands/colour-picker';
import { imageUploadIsland } from '../islands/image-upload';
import { httpMediaApi, type MediaApi } from '../islands/media/api';
import { xhrPut, type PutFn } from '../islands/media/put';
import { signInIsland } from '../islands/sign-in';
import { tilePreviewIsland } from '../islands/tile-preview';
import { AuthController } from './auth';
import { scopedHistory, scopedLocation, withBase } from '../base-path';
import {
  Navigator,
  shellSearch,
  type Entry,
  type LocalScreens,
  type ShellUi,
  type WallPort,
} from './navigator';
import { BaldosaConfirm, BaldosaToasts } from './overlays';
import { BaldosaPanel, SIDE_PANEL_MIN_WIDTH_PX } from './panel';
import { Router } from './router';
import { buiMajor, loadTileSheet } from './tile-sheet';

/** `location` and `history` as the shell sees them: paths inside the app, without `/baldosa`. */
const appLocation = scopedLocation(location);
const appHistory = scopedHistory(history);

/** Event fired on `<baldosa-app>` when the selected tile changes. */
export type TileSelectEvent = CustomEvent<TileSelection | null>;

/** How long the tile sheet waits for the tile's chunk before showing an error. */
export const TILE_CHUNK_WAIT_MS = 8000;

/** Islands this client implements, in `Baldosa-Islands` order. */
export const IMPLEMENTED_ISLANDS = [
  'sign_in',
  'tile_preview',
  'image_upload',
  'colour_picker',
] as const;

/**
 * Application shell: loads `/v1/config`, hosts the full-viewport wall, the BUI screen stack
 * (`<baldosa-panel>`: side panel ≥ 900 px, bottom sheet below), toasts, confirmations and the
 * signed-in state, and keeps the URL in step (`/@x,y` deep links, screen routes such as `/me`).
 *
 * Development and profiling:
 * - `?fixture=N` swaps the server for a synthetic N × N world (no API or bucket needed).
 * - `?bench=N` runs a scripted pan-and-zoom over N frames once the wall has loaded and logs the
 *   timings (also `window.__baldosaBench`).
 * - `/dev/gallery` (development builds only) renders every BUI conformance fixture.
 */
export class BaldosaApp extends LitElement {
  static override properties = {
    ctx: { state: true },
    user: { state: true },
    authKnown: { state: true },
    activeTab: { state: true },
    sheetOpen: { state: true },
    sidePanelOpen: { state: true },
  };

  static override styles = [
    ...ui,
    css`
      :host {
        position: fixed;
        inset: 0;
        display: block;
        background: var(--wall);
        overflow: hidden;
      }
      canvas {
        display: block;
        width: 100%;
        height: 100%;
        touch-action: none;
        outline: none;
        cursor: grab;
      }
      canvas:active {
        cursor: grabbing;
      }
      .message {
        position: absolute;
        inset: 0;
        display: grid;
        place-items: center;
        padding: calc(var(--spacing) * 8);
        pointer-events: none;
      }
      .message .card {
        max-width: 24rem;
        align-items: center;
        text-align: center;
        pointer-events: auto;
      }
      .message p {
        margin: 0;
        font-size: var(--text-sm);
      }
      .tabs {
        position: absolute;
        left: 50%;
        bottom: calc(calc(var(--spacing) * 4) + env(safe-area-inset-bottom));
        z-index: 3;
        transform: translateX(-50%);
        transition:
          transform var(--duration-slow) var(--ease-out),
          opacity var(--duration-slow) var(--ease-out),
          left var(--duration-slow) var(--ease-out);
      }
      /* Centred in the space left of the side panel. */
      .tabs.beside-panel {
        left: calc((100% - min(var(--panel-width), 100%)) / 2);
      }
      .tabs.hidden {
        opacity: 0;
        transform: translate(-50%, 150%);
        pointer-events: none;
      }
    `,
  ];

  declare ctx: RenderContext | null;
  declare user: { display_name: string } | null;
  declare authKnown: boolean;
  /** The tab whose screen is on top (`wall` when no screen is open). */
  declare activeTab: TabId;
  /** A bottom sheet covers the bottom of the screen: the tab bar steps aside. */
  declare sheetOpen: boolean;
  /** The side panel is open: the tab bar centres in the space left of it. */
  declare sidePanelOpen: boolean;

  private wall: Wall | null = null;
  private router: Router | null = null;
  private navigator: Navigator | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private dprQuery: MediaQueryList | null = null;
  private wideQuery: MediaQueryList | null = null;
  private cssSize = { width: 0, height: 0 };
  private devicePixels: { width: number; height: number } | undefined;
  private errorMessage: string | null = null;
  private canRetry = false;
  private benchFrames = 0;
  private abort: AbortController | null = null;
  private centre: Tile | null = null;
  private theme: Theme = DEFAULT_THEME;
  private islands: ReadonlyMap<string, IslandRenderer> = new Map();

  constructor() {
    super();
    this.ctx = null;
    this.user = null;
    this.authKnown = false;
    this.activeTab = 'wall';
    this.sheetOpen = false;
    this.sidePanelOpen = false;
  }

  private get panel(): BaldosaPanel | null {
    return this.renderRoot.querySelector('baldosa-panel');
  }

  override render() {
    return html`
      <canvas aria-label="Baldosa wall" tabindex="0"></canvas>
      ${this.renderTabBar()}
      ${
        this.errorMessage === null
          ? nothing
          : html`<div class="message" role="alert">
              <div class="card">
                <p>${this.errorMessage}</p>
                ${
                  this.canRetry
                    ? html`<button
                        type="button"
                        class=${buttonVariants()}
                        @click=${() => void this.boot()}
                      >
                        Try again
                      </button>`
                    : nothing
                }
              </div>
            </div>`
      }
      <baldosa-panel
        .ctx=${this.ctx}
        @bui-close=${() => this.navigator?.closeAll()}
        @panel-retry=${(e: CustomEvent<Entry>) => void this.navigator?.reload(e.detail)}
      ></baldosa-panel>
      <baldosa-toasts></baldosa-toasts>
      <baldosa-confirm></baldosa-confirm>
    `;
  }

  private renderTabBar() {
    if (!this.ctx || !this.authKnown) return nothing;
    const user = this.user;
    const tab = (id: TabId, label: string, content: unknown, onClick: () => void, aria?: string) =>
      html`<button
        type="button"
        class="dock-item"
        aria-current=${this.activeTab === id ? 'page' : nothing}
        aria-label=${aria ?? nothing}
        title=${aria ?? label}
        @click=${onClick}
      >
        ${content}<span>${label}</span>
      </button>`;
    const open = (route: string) => () => {
      const nav = this.navigator;
      if (!nav || nav.top?.route === route) return;
      nav.closeAll();
      void nav.navigate(route, null);
    };
    const classes = [
      'tabs',
      this.sheetOpen ? 'hidden' : '',
      this.sidePanelOpen ? 'beside-panel' : '',
    ]
      .filter(Boolean)
      .join(' ');
    return html`<nav class=${classes} aria-label="Main" ?inert=${this.sheetOpen}>
      <div class="dock">
        ${tab('wall', 'Wall', iconSvg('grid'), () => this.navigator?.closeAll())}
        ${
          user
            ? html`${tab('tiles', 'My tiles', iconSvg('image'), open(MY_TILES_ROUTE))}
              ${tab('wallet', 'Wallet', iconSvg('wallet'), open(WALLET_ROUTE))}
              ${tab(
                'profile',
                'Profile',
                html`<span class="dock-avatar" aria-hidden="true"
                  >${initials(user.display_name)}</span
                >`,
                open(PROFILE_ROUTE),
                `Your profile (${user.display_name})`,
              )}`
            : tab('sign_in', 'Sign in', iconSvg('sign_in'), () => this.navigator?.signIn(null))
        }
      </div>
    </nav>`;
  }

  override firstUpdated(): void {
    void this.boot();
  }

  override connectedCallback(): void {
    super.connectedCallback();
    window.addEventListener('keydown', this.handleKeydown);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    window.removeEventListener('keydown', this.handleKeydown);
    this.teardown();
  }

  private teardown(): void {
    this.abort?.abort();
    this.abort = null;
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

  private async boot(): Promise<void> {
    this.teardown();
    this.showError(null);
    const canvas = this.renderRoot.querySelector('canvas');
    if (!canvas) return;
    const params = new URLSearchParams(location.search);
    const frames = Math.floor(Number(params.get('bench') ?? '0'));
    this.benchFrames = Number.isFinite(frames) && frames > 0 ? frames : 0;

    // Fixture mode serves a synthetic world through a fake fetch; otherwise the real network.
    const fixtureSize = Math.floor(Number(params.get('fixture') ?? '0'));
    const fixture =
      Number.isFinite(fixtureSize) && fixtureSize >= 1
        ? new FixtureWorld(Math.min(fixtureSize, FIXTURE_MAX_SIZE))
        : null;
    const fetchFn: typeof fetch = fixture ? fixture.fetch() : window.fetch.bind(window);
    const apiBase = fixture ? FIXTURE_API_BASE : env.apiBaseUrl;

    const abort = new AbortController();
    this.abort = abort;
    let config: ClientConfig;
    try {
      config = await loadClientConfig(fetchFn, apiBase, abort.signal);
    } catch (err) {
      if (abort.signal.aborted) return;
      console.warn('baldosa: /v1/config failed', err);
      this.showError(
        'Baldosa could not reach its server. Check your connection and try again.',
        true,
      );
      return;
    }
    if (abort.signal.aborted) return;
    allowConfiguredCdn(config.cdn_base_url);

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
      onViewChange: (centre, zoomDp) => {
        this.centre = centre;
        if (!this.wall?.selection && !this.navigator?.hasScreens)
          this.router?.viewChanged(centre, zoomDp);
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
    this.islands = new Map<string, IslandRenderer>([
      [
        'sign_in',
        signInIsland({
          signInUrl: authUrls(config).signInUrl,
          returnTo: () => withBase(this.navigator?.signInReturnRoute() ?? '/'),
        }),
      ],
      ['tile_preview', tilePreviewIsland],
      [
        'image_upload',
        imageUploadIsland({
          media: fakeMedia?.api ?? httpMediaApi(api),
          put: fakeMedia?.put ?? xhrPut(),
          cdnBaseUrl: config.cdn_base_url,
          variantSizes: images.variant_sizes_px,
          maxSidePx: images.max_original_side_px,
          maxMegapixels: images.max_original_megapixels,
        }),
      ],
      ['colour_picker', colourPickerIsland],
    ]);
    const navigator = new Navigator({
      api,
      auth,
      history: appHistory,
      location: appLocation,
      ui: this.shellUi(),
      ...(local ? { local } : {}),
      loadTile: async (tile) => {
        const wall = this.wall;
        const info = wall ? await wall.tileAt(tile, TILE_CHUNK_WAIT_MS) : null;
        if (info === undefined) throw new Error('The tile could not be loaded.');
        return loadTileSheet(
          { x: tile.x, y: tile.y, tile: info },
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
        this.syncPanel();
      },
    });
    this.navigator = navigator;
    auth.subscribe((state) => {
      this.user = state ?? null;
      this.authKnown = state !== undefined;
    });
    void auth.refresh();

    const storage = (() => {
      try {
        return window.localStorage;
      } catch {
        return null;
      }
    })();
    this.setTheme(storedTheme(storage) ?? DEFAULT_THEME);
    void api
      .theme()
      .then((theme) => {
        if (theme.version !== this.theme.version || this.theme === DEFAULT_THEME) {
          storeTheme(storage, theme);
          this.setTheme(theme);
        }
      })
      .catch((err: unknown) => {
        console.warn('baldosa: theme failed', err);
      });

    this.wideQuery = matchMedia(`(min-width: ${SIDE_PANEL_MIN_WIDTH_PX}px)`);
    this.wideQuery.addEventListener('change', this.handleWideChange);
    this.handleWideChange();
  }

  private setTheme(theme: Theme): void {
    this.theme = theme;
    applyTheme(this, theme);
    if (this.navigator) this.ctx = { host: this.navigator, theme, islands: this.islands };
  }

  private syncPanel(): void {
    const panel = this.panel;
    const nav = this.navigator;
    if (!panel || !nav) return;
    panel.entries = [...nav.stack];
    panel.busy = nav.busy;
    this.syncTabs();
  }

  /** Which tab is current, and whether a sheet or side panel is in the tab bar's way. */
  private syncTabs(): void {
    const top = this.navigator?.top ?? null;
    const path = top?.route.split('?')[0] ?? '';
    this.activeTab = TAB_OF_ROUTE[path] ?? (top ? this.activeTab : 'wall');
    const wide = this.wideQuery?.matches ?? true;
    const floating =
      top !== null && top.presentation !== 'root' && top.presentation !== 'full_screen';
    this.sheetOpen = floating && !wide;
    this.sidePanelOpen = floating && wide;
  }

  private shellUi(): ShellUi {
    const toasts = (): BaldosaToasts | null => this.renderRoot.querySelector('baldosa-toasts');
    const dialog = (): BaldosaConfirm | null => this.renderRoot.querySelector('baldosa-confirm');
    const copy = async (text: string): Promise<boolean> => {
      try {
        await window.navigator.clipboard.writeText(text);
        return true;
      } catch {
        return false;
      }
    };
    return {
      toast: (t: Toast) => toasts()?.show(t),
      confirm: (c: Confirm) => dialog()?.ask(c) ?? Promise.resolve(false),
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
        toasts()?.show(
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
    this.dispatchEvent(
      new CustomEvent<TileSelection | null>('tile-select', {
        detail: selection,
        bubbles: true,
        composed: true,
      }),
    );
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

  /** Escape closes the top screen (the confirmation dialog handles its own Escape). */
  private readonly handleKeydown = (e: KeyboardEvent): void => {
    if (e.key !== 'Escape' || e.defaultPrevented) return;
    const dialog = this.renderRoot.querySelector<BaldosaConfirm>('baldosa-confirm');
    if (dialog?.open) return;
    const top = this.navigator?.top;
    if (!top || top.presentation === 'root') return;
    e.preventDefault();
    this.navigator?.dismiss();
  };

  private readonly handleWideChange = (): void => {
    const panel = this.panel;
    if (panel) panel.wide = this.wideQuery?.matches ?? true;
    this.syncTabs();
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
    (window as unknown as { __baldosaBench?: unknown }).__baldosaBench = report;
    console.info('baldosa bench', JSON.stringify(report));
  }

  private showError(message: string | null, canRetry = false): void {
    this.errorMessage = message;
    this.canRetry = canRetry;
    this.requestUpdate();
  }
}

if (!customElements.get('baldosa-app')) {
  customElements.define('baldosa-app', BaldosaApp);
}

declare global {
  interface HTMLElementTagNameMap {
    'baldosa-app': BaldosaApp;
  }
  interface HTMLElementEventMap {
    'tile-select': TileSelectEvent;
  }
}

type TabId = 'wall' | 'tiles' | 'wallet' | 'profile' | 'sign_in';

const MY_TILES_ROUTE = '/me/tiles';
const WALLET_ROUTE = '/wallet';
const PROFILE_ROUTE = '/me';

/** The tab a top-level screen belongs to. */
const TAB_OF_ROUTE: Readonly<Record<string, TabId>> = {
  [MY_TILES_ROUTE]: 'tiles',
  [WALLET_ROUTE]: 'wallet',
  [PROFILE_ROUTE]: 'profile',
  '/sign-in': 'sign_in',
};

/** A function call, so TypeScript does not narrow `aborted` across `await`s. */
function isAborted(abort: AbortController): boolean {
  return abort.signal.aborted;
}

/** Shareable URL of a tile. */
export function tileUrl(origin: string, x: number, y: number): string {
  return `${origin}${formatDeepLink(x, y)}`;
}
