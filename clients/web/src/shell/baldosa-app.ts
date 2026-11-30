import { LitElement, css, html, nothing } from 'lit';
import { env, loadClientConfig, type ClientConfig } from '../config';
import { FIXTURE_API_BASE, FIXTURE_MAX_SIZE, FixtureWorld } from '../grid/fixture';
import { formatDeepLink } from '../grid/deeplink';
import { drawingBufferSize } from '../grid/view';
import { Wall, type TileSelection } from '../grid/wall';
import { Router } from './router';

/** Event fired on `<baldosa-app>` when the selected tile changes (the tile sheet arrives in M2). */
export type TileSelectEvent = CustomEvent<TileSelection | null>;

/**
 * Application shell: loads `/v1/config`, hosts the full-viewport wall and keeps the URL in step
 * with it (`/@x,y` deep links). The side panel / bottom sheet and BUI screens arrive in M2.
 *
 * Development and profiling:
 * - `?fixture=N` swaps the server for a synthetic N × N world (no API or bucket needed).
 * - `?bench=N` runs a scripted pan-and-zoom over N frames once the wall has loaded and logs the
 *   timings (also `window.__baldosaBench`).
 */
export class BaldosaApp extends LitElement {
  static override styles = css`
    :host {
      position: fixed;
      inset: 0;
      display: block;
      background: #0b0d12;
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
      margin: 0;
      padding: 2rem;
      color: #e6e8ee;
      font:
        1rem/1.5 system-ui,
        sans-serif;
      text-align: center;
      pointer-events: none;
    }
    .message button {
      pointer-events: auto;
      margin-top: 1rem;
      font: inherit;
    }
  `;

  private wall: Wall | null = null;
  private router: Router | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private dprQuery: MediaQueryList | null = null;
  private cssSize = { width: 0, height: 0 };
  private devicePixels: { width: number; height: number } | undefined;
  private errorMessage: string | null = null;
  private canRetry = false;
  private benchFrames = 0;
  private abort: AbortController | null = null;

  override render() {
    return html`
      <canvas aria-label="Baldosa wall" tabindex="0"></canvas>
      ${
        this.errorMessage === null
          ? nothing
          : html`<div class="message" role="alert">
              <div>
                <p>${this.errorMessage}</p>
                ${
                  this.canRetry
                    ? html`<button type="button" @click=${() => void this.boot()}>
                        Try again
                      </button>`
                    : nothing
                }
              </div>
            </div>`
      }
    `;
  }

  override firstUpdated(): void {
    void this.boot();
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.teardown();
  }

  private teardown(): void {
    this.abort?.abort();
    this.abort = null;
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.dprQuery?.removeEventListener('change', this.handleDprChange);
    this.dprQuery = null;
    window.removeEventListener('popstate', this.handlePopState);
    this.router?.dispose();
    this.router = null;
    this.wall?.dispose();
    this.wall = null;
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

    const result = Wall.create({
      canvas,
      config,
      fetchFn,
      onSelect: (selection, byUser) => {
        this.handleSelect(selection, byUser);
      },
      onViewChange: (centre) => {
        if (!this.wall?.selection) this.router?.viewChanged(centre);
      },
      onStatus: (message) => {
        this.showError(message);
      },
    });
    if (!result.ok) {
      this.showError(`The wall needs WebGL2 to draw. ${result.reason}`);
      return;
    }
    const wall = result.wall;
    this.wall = wall;
    this.router = new Router({ location, history });
    this.applyRoute();
    window.addEventListener('popstate', this.handlePopState);
    this.observeSize(canvas);
    this.watchDevicePixelRatio();
    await wall.start();
    if (this.benchFrames > 0) void this.runBenchmark();
  }

  private applyRoute(): void {
    const route = this.router?.current();
    const wall = this.wall;
    if (!wall) return;
    if (route) {
      wall.goTo(route.tile, route.kind === 'tile', this.cssSize.width > 0 && wall.bounds !== null);
      if (route.kind === 'view') wall.select(null, false);
    } else {
      wall.select(null, false);
    }
  }

  private handleSelect(selection: TileSelection | null, byUser: boolean): void {
    this.dispatchEvent(
      new CustomEvent<TileSelection | null>('tile-select', {
        detail: selection,
        bubbles: true,
        composed: true,
      }),
    );
    if (!byUser || !this.router) return;
    if (selection) {
      this.router.selectTile(selection);
    } else {
      const centre = this.router.current()?.tile;
      if (centre) this.router.clearSelection(centre);
    }
  }

  private readonly handlePopState = (): void => {
    this.applyRoute();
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
    const report = { ...summary, path: location.pathname, fixture: location.search };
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

/** Shareable URL of a tile (used by the tile sheet in M2). */
export function tileUrl(origin: string, x: number, y: number): string {
  return `${origin}${formatDeepLink(x, y)}`;
}
