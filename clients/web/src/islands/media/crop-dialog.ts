/**
 * The square-crop dialog of the `image_upload` island (docs/08-media-pipeline.md §2.1): a fixed
 * square viewport over the picture; the user pans (drag, arrow keys) and zooms (wheel, pinch, the
 * zoom slider, `+` / `-`) the picture under it. The result is a crop in source pixels (see
 * `crop.ts`). For the tile picture (position 0) it also shows how the square will look as a tile.
 */
import { LitElement, html, nothing } from 'lit';
import { buttonVariants } from '../../ui';
import {
  centredCrop,
  clampCrop,
  finalCrop,
  maxZoom,
  panCrop,
  sourcePoint,
  viewToSource,
  zoomCropBy,
  zoomOf,
  type Crop,
} from './crop';
import type { Decoded } from './decode';

/** Arrow keys move by this share of the crop side (Shift: {@link KEY_PAN_FAST}). */
const KEY_PAN = 0.02;
const KEY_PAN_FAST = 0.1;
/** `+` / `-` zoom step. */
const KEY_ZOOM = 1.1;
/** Wheel zoom sensitivity (per pixel of `deltaY`). */
const WHEEL_ZOOM = 0.002;
/** The viewport square leaves this share of the stage on each side to show what is cut off. */
const STAGE_MARGIN = 0.08;
/** Tile preview edge in CSS px (a mid-zoom tile on the wall). */
const TILE_PREVIEW_PX = 64;

export interface CropRequest {
  readonly image: Decoded;
  readonly crop: Crop | null;
  readonly minCropPx: number;
  /** Position 0: show the tile preview. */
  readonly asTile: boolean;
  readonly title: string;
}

export class BaldosaCropDialog extends LitElement {
  static override properties = {
    request: { state: true },
    crop: { state: true },
  };

  declare request: CropRequest | null;
  declare crop: Crop | null;
  private resolve: ((crop: Crop | null) => void) | null = null;
  private readonly pointers = new Map<number, { x: number; y: number }>();
  private readonly titleId = `crop-title-${Math.random().toString(36).slice(2)}`;
  private readonly helpId = `${this.titleId}-help`;

  constructor() {
    super();
    this.request = null;
    this.crop = null;
  }

  protected override createRenderRoot(): HTMLElement {
    return this;
  }

  /** Opens the dialog; resolves with the chosen crop (integers), or `null` when cancelled. */
  edit(request: CropRequest): Promise<Crop | null> {
    this.resolve?.(null);
    this.request = request;
    this.crop = clampCrop(
      request.crop ?? centredCrop(request.image),
      request.image,
      request.minCropPx,
    );
    return new Promise((resolve) => {
      this.resolve = resolve;
      void this.updateComplete.then(() => {
        const dialog = this.querySelector('dialog');
        if (dialog && !dialog.open) {
          if (typeof dialog.showModal === 'function') dialog.showModal();
          else dialog.setAttribute('open', '');
        }
        this.draw();
        this.querySelector<HTMLElement>('.crop-stage canvas')?.focus();
      });
    });
  }

  private finish(result: Crop | null): void {
    const req = this.request;
    const resolve = this.resolve;
    this.resolve = null;
    const dialog = this.querySelector('dialog');
    if (dialog?.open) {
      if (typeof dialog.close === 'function') dialog.close();
      else dialog.removeAttribute('open');
    }
    this.request = null;
    this.pointers.clear();
    resolve?.(result && req ? finalCrop(result, req.image, req.minCropPx) : null);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.finish(null);
  }

  protected override updated(): void {
    this.draw();
  }

  private setCrop(c: Crop): void {
    this.crop = c;
  }

  private get stage(): HTMLCanvasElement | null {
    return this.querySelector<HTMLCanvasElement>('.crop-stage canvas');
  }

  /** Stage geometry in CSS px: canvas edge, viewport edge and margin. */
  private geometry(): { edge: number; view: number; margin: number } | null {
    const canvas = this.stage;
    const edge = canvas?.clientWidth ?? 0;
    if (!(edge > 0)) return null;
    const margin = edge * STAGE_MARGIN;
    return { edge, view: edge - 2 * margin, margin };
  }

  private draw(): void {
    const req = this.request;
    const crop = this.crop;
    const canvas = this.stage;
    const g = this.geometry();
    if (!req || !crop || !canvas || !g) return;
    const dpr = window.devicePixelRatio || 1;
    const px = Math.round(g.edge * dpr);
    if (canvas.width !== px) canvas.width = px;
    if (canvas.height !== px) canvas.height = px;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, g.edge, g.edge);
    const k = g.view / crop.size;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(
      req.image.source,
      g.margin - crop.x * k,
      g.margin - crop.y * k,
      req.image.width * k,
      req.image.height * k,
    );
    // Dim what is cut off; outline the square.
    ctx.fillStyle = 'rgb(0 0 0 / 55%)';
    ctx.beginPath();
    ctx.rect(0, 0, g.edge, g.edge);
    ctx.rect(g.margin, g.margin, g.view, g.view);
    ctx.fill('evenodd');
    ctx.strokeStyle = '#ffffff';
    ctx.lineWidth = 1;
    ctx.strokeRect(g.margin + 0.5, g.margin + 0.5, g.view - 1, g.view - 1);

    const tile = this.querySelector<HTMLCanvasElement>('.crop-tile canvas');
    if (tile) {
      const tp = Math.round(TILE_PREVIEW_PX * dpr);
      if (tile.width !== tp) tile.width = tp;
      if (tile.height !== tp) tile.height = tp;
      const t = tile.getContext('2d');
      if (t) {
        t.imageSmoothingQuality = 'high';
        t.clearRect(0, 0, tp, tp);
        t.drawImage(req.image.source, crop.x, crop.y, crop.size, crop.size, 0, 0, tp, tp);
      }
    }
  }

  private pan(dxView: number, dyView: number): void {
    const req = this.request;
    const crop = this.crop;
    const g = this.geometry();
    if (!req || !crop || !g) return;
    this.setCrop(
      panCrop(
        crop,
        -viewToSource(crop, g.view, dxView),
        -viewToSource(crop, g.view, dyView),
        req.image,
        req.minCropPx,
      ),
    );
  }

  /** Zooms by `factor` around a stage point (CSS px from the canvas's top left), else the centre. */
  private zoomBy(factor: number, at?: { x: number; y: number }): void {
    const req = this.request;
    const crop = this.crop;
    const g = this.geometry();
    if (!req || !crop || !g) return;
    const anchor = at ? sourcePoint(crop, g.view, at.x - g.margin, at.y - g.margin) : undefined;
    const zoom = zoomOf(crop, req.image, req.minCropPx) * factor;
    this.setCrop(zoomCropBy(crop, zoom, req.image, req.minCropPx, anchor));
  }

  private local(e: { clientX: number; clientY: number }): { x: number; y: number } {
    const r = this.stage?.getBoundingClientRect();
    return { x: e.clientX - (r?.left ?? 0), y: e.clientY - (r?.top ?? 0) };
  }

  private readonly onPointerDown = (e: PointerEvent): void => {
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    this.pointers.set(e.pointerId, this.local(e));
  };

  private readonly onPointerMove = (e: PointerEvent): void => {
    const prev = this.pointers.get(e.pointerId);
    if (!prev) return;
    const p = this.local(e);
    if (this.pointers.size === 1) {
      this.pointers.set(e.pointerId, p);
      this.pan(p.x - prev.x, p.y - prev.y);
      return;
    }
    // Pinch: the distance between the first two pointers sets the zoom, around their midpoint.
    const others = [...this.pointers.entries()].filter(([id]) => id !== e.pointerId);
    const other = others[0]?.[1];
    this.pointers.set(e.pointerId, p);
    if (!other) return;
    const before = Math.hypot(prev.x - other.x, prev.y - other.y);
    const after = Math.hypot(p.x - other.x, p.y - other.y);
    if (before > 0 && after > 0) {
      this.zoomBy(after / before, { x: (p.x + other.x) / 2, y: (p.y + other.y) / 2 });
    }
  };

  private readonly onPointerUp = (e: PointerEvent): void => {
    this.pointers.delete(e.pointerId);
  };

  private readonly onWheel = (e: WheelEvent): void => {
    e.preventDefault();
    this.zoomBy(Math.exp(-e.deltaY * WHEEL_ZOOM), this.local(e));
  };

  private readonly onKeydown = (e: KeyboardEvent): void => {
    const crop = this.crop;
    const g = this.geometry();
    if (!crop || !g) return;
    const step = g.view * (e.shiftKey ? KEY_PAN_FAST : KEY_PAN);
    const moves: Record<string, [number, number]> = {
      ArrowLeft: [step, 0],
      ArrowRight: [-step, 0],
      ArrowUp: [0, step],
      ArrowDown: [0, -step],
    };
    const move = moves[e.key];
    if (move) {
      // Arrow keys move the crop square over the picture (the picture moves the other way).
      this.pan(move[0], move[1]);
    } else if (e.key === '+' || e.key === '=') {
      this.zoomBy(KEY_ZOOM);
    } else if (e.key === '-' || e.key === '_') {
      this.zoomBy(1 / KEY_ZOOM);
    } else if (e.key === 'Home' && this.request) {
      this.setCrop(centredCrop(this.request.image));
    } else {
      return;
    }
    e.preventDefault();
  };

  private readonly onDialogKeydown = (e: KeyboardEvent): void => {
    if (e.key !== 'Escape') return;
    // Escape closes only this dialog, not the screen underneath.
    e.preventDefault();
    e.stopPropagation();
    this.finish(null);
  };

  private describe(): string {
    const req = this.request;
    const crop = this.crop;
    if (!req || !crop) return '';
    const c = finalCrop(crop, req.image, req.minCropPx);
    return `Square of ${c.size} pixels, ${c.x} from the left and ${c.y} from the top of a ${req.image.width} by ${req.image.height} picture.`;
  }

  override render() {
    const req = this.request;
    const crop = this.crop;
    if (!req || !crop) return html`<dialog class="crop-dialog dialog"></dialog>`;
    const zoom = zoomOf(crop, req.image, req.minCropPx);
    const top = maxZoom(req.image, req.minCropPx);
    return html`<dialog
      class="crop-dialog dialog"
      aria-labelledby=${this.titleId}
      @keydown=${this.onDialogKeydown}
      @cancel=${(e: Event) => {
        e.preventDefault();
        this.finish(null);
      }}
    >
      <div class="dialog-header">
        <h2 id=${this.titleId} class="dialog-title">${req.title}</h2>
        <p id=${this.helpId} class="dialog-description">
          Drag to move the picture, scroll or pinch to zoom. With the keyboard: arrow keys move, +
          and − zoom, Home resets.
        </p>
      </div>
      <div class="crop-stage">
        <canvas
          tabindex="0"
          role="img"
          aria-roledescription="crop area"
          aria-label=${`Crop area. ${this.describe()}`}
          aria-describedby=${this.helpId}
          @pointerdown=${this.onPointerDown}
          @pointermove=${this.onPointerMove}
          @pointerup=${this.onPointerUp}
          @pointercancel=${this.onPointerUp}
          @wheel=${this.onWheel}
          @keydown=${this.onKeydown}
        ></canvas>
      </div>
      <div class="crop-controls">
        <label class="crop-zoom">
          <span>Zoom</span>
          <input
            type="range"
            min="1"
            max=${top}
            step="any"
            .value=${String(zoom)}
            ?disabled=${top <= 1}
            aria-valuetext=${`${zoom.toFixed(1)}×`}
            @input=${(e: Event) => {
              const z = Number((e.target as HTMLInputElement).value);
              if (Number.isFinite(z)) this.setCrop(zoomCropBy(crop, z, req.image, req.minCropPx));
            }}
          />
        </label>
        ${
          req.asTile
            ? html`<figure class="crop-tile">
                <canvas aria-hidden="true"></canvas>
                <figcaption>As a tile</figcaption>
              </figure>`
            : nothing
        }
      </div>
      <p class="sr-only" aria-live="polite">${this.describe()}</p>
      <div class="dialog-footer">
        <button
          type="button"
          class=${buttonVariants({ variant: 'outline' })}
          @click=${() => {
            this.finish(null);
          }}
        >
          Cancel
        </button>
        <button
          type="button"
          class=${buttonVariants()}
          @click=${() => {
            this.finish(this.crop);
          }}
        >
          Use this crop
        </button>
      </div>
    </dialog>`;
  }
}

if (!customElements.get('baldosa-crop-dialog')) {
  customElements.define('baldosa-crop-dialog', BaldosaCropDialog);
}

declare global {
  interface HTMLElementTagNameMap {
    'baldosa-crop-dialog': BaldosaCropDialog;
  }
}
