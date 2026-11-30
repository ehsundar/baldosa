import { LitElement, css, html, nothing } from 'lit';
import {
  buildTestPattern,
  centredWorld,
  worldHeight,
  worldWidth,
  type WorldBounds,
} from '../grid/instances';
import { GridRenderer } from '../grid/renderer';
import { drawingBufferSize, fitTileSize } from '../grid/view';

/** M0 test world: 64 × 64 tiles centred on the origin, matching the local seed size. */
export const TEST_WORLD_SIZE = 64;
/** Upper bound for the `?world=N` profiling override (N × N instances). */
export const MAX_TEST_WORLD_SIZE = 1024;

/**
 * Application shell. For M0 it hosts the full-viewport grid canvas with a test pattern; routing,
 * the side panel / bottom sheet and BUI screens arrive in M2.
 *
 * Profiling: `?bench=N` renders N frames back to back once the canvas is sized and logs the
 * timings (also exposed as `window.__baldosaBench`); `?world=N` swaps in an N × N test world.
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
    }
    .message {
      position: absolute;
      inset: 0;
      display: grid;
      place-items: center;
      padding: 2rem;
      color: #e6e8ee;
      font:
        1rem/1.5 system-ui,
        sans-serif;
      text-align: center;
    }
  `;

  private renderer: GridRenderer | null = null;
  private resizeObserver: ResizeObserver | null = null;
  private dprQuery: MediaQueryList | null = null;
  private cssSize = { width: 0, height: 0 };
  private devicePixels: { width: number; height: number } | undefined;
  private errorMessage: string | null = null;
  private world: WorldBounds = centredWorld(TEST_WORLD_SIZE, TEST_WORLD_SIZE);
  private benchFrames = 0;

  override render() {
    return html`
      <canvas aria-label="Baldosa wall"></canvas>
      ${
        this.errorMessage === null
          ? nothing
          : html`<p class="message" role="alert">${this.errorMessage}</p>`
      }
    `;
  }

  override firstUpdated(): void {
    const canvas = this.renderRoot.querySelector('canvas');
    if (!canvas) return;
    const result = GridRenderer.create(canvas);
    if (!result.ok) {
      this.showError(`The wall needs WebGL2 to draw. ${result.reason}`);
      return;
    }
    this.renderer = result.renderer;
    this.readProfilingParams();
    const { data, count } = buildTestPattern(this.world);
    this.renderer.setInstances(data, count);
    this.observeSize(canvas);
    this.watchDevicePixelRatio();
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.resizeObserver?.disconnect();
    this.resizeObserver = null;
    this.dprQuery?.removeEventListener('change', this.handleDprChange);
    this.dprQuery = null;
    this.renderer?.dispose();
    this.renderer = null;
  }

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
    const renderer = this.renderer;
    if (!renderer) return;
    const dpr = window.devicePixelRatio || 1;
    const { width, height } = this.cssSize;
    const buffer = drawingBufferSize(width, height, dpr, this.devicePixels);
    renderer.camera.x = (this.world.minX + this.world.maxX + 1) / 2;
    renderer.camera.y = (this.world.minY + this.world.maxY + 1) / 2;
    renderer.camera.tileSize = fitTileSize(
      width,
      height,
      worldWidth(this.world),
      worldHeight(this.world),
    );
    renderer.resize(buffer.width, buffer.height, dpr);
    if (this.benchFrames > 0 && width > 0 && height > 0) this.runBenchmark();
  }

  private readProfilingParams(): void {
    const params = new URLSearchParams(location.search);
    const size = Math.floor(Number(params.get('world') ?? TEST_WORLD_SIZE));
    if (Number.isFinite(size) && size >= 1) {
      const n = Math.min(size, MAX_TEST_WORLD_SIZE);
      this.world = centredWorld(n, n);
    }
    const frames = Math.floor(Number(params.get('bench') ?? '0'));
    this.benchFrames = Number.isFinite(frames) && frames > 0 ? frames : 0;
  }

  private runBenchmark(): void {
    const frames = this.benchFrames;
    this.benchFrames = 0;
    // Run after the pending on-demand frame so the drawing buffer has its real size.
    requestAnimationFrame(() => {
      const renderer = this.renderer;
      if (!renderer) return;
      const summary = renderer.benchmark(frames);
      const report = {
        ...summary,
        tiles: worldWidth(this.world) * worldHeight(this.world),
        buffer: `${renderer.bufferWidth}x${renderer.bufferHeight}`,
        dpr: window.devicePixelRatio,
      };
      (window as unknown as { __baldosaBench?: unknown }).__baldosaBench = report;
      console.info('baldosa bench', JSON.stringify(report));
    });
  }

  private showError(message: string): void {
    this.errorMessage = message;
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
}
