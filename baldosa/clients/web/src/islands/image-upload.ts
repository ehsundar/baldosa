/**
 * `image_upload` island (docs/12-server-driven-ui.md §4.2, docs/08-media-pipeline.md §2–3): the
 * ordered picture list of a listing. Position 0 is the tile.
 *
 * - Add: file picker, drag and drop onto the island, or paste. Each file is checked against the caps
 *   (props from `[limits.images]`, plus side / megapixel caps from `/v1/config`), decoded with its
 *   EXIF orientation, downscaled if it is over the pixel cap, then square-cropped.
 * - Upload: slot → direct `PUT` with progress (cancel, retry) → complete with the crop → processing
 *   is polled until ready (`media/job.ts`). The original bytes are sent with the crop rectangle; the
 *   server crops (docs/08 §2: "submit a square crop").
 * - Reorder (drag, or the move buttons), remove, re-crop (pictures picked in this session; earlier
 *   pictures can be replaced), first = tile badge.
 *
 * The island is a form input: it writes the ordered image ids under `name` (§5), validates `min` /
 * `max` and in-flight uploads, and shows server field errors. It announces its tile picture to
 * `tile_preview` and its accents to `colour_picker` (`form-link.ts`).
 */
import { html, nothing, type PropertyValues } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import type { IslandRenderer } from '../bui/host';
import { InputElement } from '../bui/elements/inputs';
import { iconSvg } from '../bui/icons';
import { badgeVariants, buttonVariants } from '../ui';
import type { ComponentOf } from '../bui/types';
import { emitIslandField, type IslandField, type IslandFieldSource } from './form-link';
import { imageUrl, type ImageInfo, type MediaApi } from './media/api';
import { BaldosaCropDialog } from './media/crop-dialog';
import { centredCrop, type Crop } from './media/crop';
import { cropThumbnail, decodeImage, downscale, headBytes, type Decoded } from './media/decode';
import { ImageJob, type JobDeps, type JobSource, type JobState } from './media/job';
import type { PutFn } from './media/put';
import {
  SNIFF_BYTES,
  checkDimensions,
  checkFile,
  contentTypeOf,
  formatBytes,
  formatTypes,
  sniffImageType,
  type ImageRules,
} from './media/validate';

type UploadNode = Extract<ComponentOf<'native'>, { island: 'image_upload' }>;
export type ImageUploadProps = UploadNode['props'];

export interface ImageUploadServices {
  readonly media: MediaApi;
  readonly put: PutFn;
  /** `/v1/config` `cdn_base_url` (variant URLs when the server lists none). */
  readonly cdnBaseUrl: string;
  /** `/v1/config` `limits.images.variant_sizes_px`. */
  readonly variantSizes: readonly number[];
  /** `/v1/config` `limits.images.max_original_side_px` / `max_original_megapixels`. */
  readonly maxSidePx: number | null;
  readonly maxMegapixels: number | null;
  /** Test hooks. */
  readonly decode?: (blob: Blob) => Promise<Decoded>;
  readonly thumbnail?: (img: Decoded, crop: Crop, px: number) => Promise<string>;
  readonly jobDeps?: Partial<Pick<JobDeps, 'now' | 'sleep' | 'pollIntervalMs' | 'pollTimeoutMs'>>;
}

/** Thumbnail edge in the list, CSS px. */
const THUMB_CSS_PX = 72;
/** Edge of the local crop preview (also feeds the live tile preview until processed), px. */
const LOCAL_PREVIEW_PX = 256;
/** Edge a live `tile_preview` draws at, CSS px (`.tile-preview` is 12 rem). */
const TILE_PREVIEW_CSS_PX = 192;

/** The picture as picked in this session: enough to crop it again or upload it again. */
interface LocalSource {
  readonly blob: Blob;
  readonly contentType: string;
  readonly width: number;
  readonly height: number;
  crop: Crop;
}

interface Item {
  readonly key: number;
  /** The id the form submits (for a re-crop: the old one until the new one is known). */
  imageId: string | null;
  job: ImageJob | null;
  state: JobState | null;
  info: ImageInfo | null;
  /** Object URL of the local crop preview (revoked on removal). */
  localThumb: string | null;
  local: LocalSource | null;
  /** From `value`: not uploaded in this session. */
  readonly existing: boolean;
}

let nextKey = 0;

/** The small icon buttons beside each picture. */
const ICON_BUTTON = buttonVariants({ variant: 'ghost', size: 'icon' });

const IN_FLIGHT = new Set(['requesting', 'uploading', 'completing']);

function sameIds(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

export class BaldosaImageUpload
  extends InputElement<ImageUploadProps>
  implements IslandFieldSource
{
  static override properties = {
    ...InputElement.properties,
    services: { attribute: false },
    items: { state: true },
    notice: { state: true },
    announcement: { state: true },
    dragOver: { state: true },
    preparing: { state: true },
  };

  declare services: ImageUploadServices;
  declare items: Item[];
  declare notice: string | null;
  declare announcement: string;
  declare dragOver: boolean;
  declare preparing: boolean;
  private appliedValue: readonly string[] | null = null;
  private dragKey: number | null = null;
  private replaceKey: number | null = null;
  private readonly labelId = `${this.controlId}-label`;

  constructor() {
    super();
    this.items = [];
    this.notice = null;
    this.announcement = '';
    this.dragOver = false;
    this.preparing = false;
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.setAttribute('data-island-field', '');
    document.addEventListener('paste', this.onPaste);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    document.removeEventListener('paste', this.onPaste);
    for (const item of this.items) this.dispose(item);
    this.items = [];
    this.appliedValue = null;
  }

  // --- InputElement ------------------------------------------------------------------------------

  private get props(): ImageUploadProps {
    return this.node;
  }

  private get rules(): ImageRules {
    const p = this.props;
    return {
      acceptedTypes: Array.isArray(p.accepted_types) ? p.accepted_types : [],
      maxBytes: p.max_bytes,
      minCropPx: p.min_crop_px,
      maxSidePx: this.services.maxSidePx,
      maxMegapixels: this.services.maxMegapixels,
    };
  }

  private get maxItems(): number {
    return Number.isInteger(this.props.max) ? this.props.max : 0;
  }

  protected resetValue(): void {
    const value = Array.isArray(this.props.value)
      ? this.props.value.filter((v): v is string => typeof v === 'string')
      : [];
    // A re-fetched screen with the same pictures keeps what is on screen (and uploads in flight).
    if (this.appliedValue && sameIds(this.appliedValue, value)) return;
    this.appliedValue = value;
    for (const item of this.items) this.dispose(item);
    this.items = value.map((id) => this.existingItem(id));
  }

  protected override updated(changed: PropertyValues): void {
    super.updated(changed);
    if (changed.has('items')) emitIslandField(this, this.islandField());
  }

  /** Ids the form submits: every picture with an id that has not failed. */
  formValue(): string[] {
    return this.items.flatMap((i) =>
      i.imageId !== null && i.state?.phase !== 'failed' ? [i.imageId] : [],
    );
  }

  check(): string | null {
    if (this.items.some((i) => IN_FLIGHT.has(i.state?.phase ?? ''))) {
      return 'Wait for the pictures to finish uploading.';
    }
    if (this.items.some((i) => i.state?.phase === 'failed')) {
      return 'Remove or retry the pictures that could not be uploaded.';
    }
    const count = this.formValue().length;
    const min = Number.isInteger(this.props.min) ? (this.props.min ?? 0) : 0;
    if (count < min) return min === 1 ? 'Add a picture.' : `Add at least ${min} pictures.`;
    if (count > this.maxItems) return `Up to ${this.maxItems} pictures.`;
    return null;
  }

  islandField(): IslandField {
    const accents: string[] = [];
    for (const item of this.items) {
      const a = item.info?.accent;
      if (a && !accents.includes(a)) accents.push(a);
    }
    const first = this.items[0];
    return {
      kind: 'image_upload',
      name: this.props.name,
      tile: first
        ? { url: this.urlOf(first, TILE_PREVIEW_CSS_PX), accent: first.info?.accent ?? null }
        : null,
      accents,
    };
  }

  // --- Items -------------------------------------------------------------------------------------

  private jobDeps(): JobDeps {
    return { api: this.services.media, put: this.services.put, ...this.services.jobDeps };
  }

  private existingItem(id: string): Item {
    const item: Item = {
      key: ++nextKey,
      imageId: id,
      job: null,
      state: null,
      info: null,
      localThumb: null,
      local: null,
      existing: true,
    };
    this.launch(item, { kind: 'existing', imageId: id }, { x: 0, y: 0, size: 0 });
    return item;
  }

  /** Starts a job for `item` (replacing any earlier one); its progress updates the item. */
  private launch(item: Item, source: JobSource, crop: Crop): void {
    item.job?.cancel();
    const job: ImageJob = new ImageJob(source, crop, this.jobDeps(), (state) => {
      if (item.job !== job) return;
      item.state = state;
      if (state.imageId !== null && state.phase !== 'failed') item.imageId = state.imageId;
      if (state.info) item.info = state.info;
      this.touch();
    });
    item.job = job;
    item.state = job.state;
    // Started after the current update, so progress never lands mid-render.
    queueMicrotask(() => void job.run());
  }

  private touch(): void {
    this.items = [...this.items];
    if (this.error) this.error = this.check();
  }

  private dispose(item: Item): void {
    item.job?.cancel();
    item.job = null;
    if (item.localThumb) URL.revokeObjectURL(item.localThumb);
    item.localThumb = null;
  }

  private urlOf(item: Item, cssPx: number): string | null {
    const px = cssPx * (globalThis.devicePixelRatio || 1);
    if (item.info?.status === 'ready' && item.imageId !== null) {
      return imageUrl(
        { id: item.imageId, urls: item.info.urls },
        px,
        this.services.cdnBaseUrl,
        this.services.variantSizes,
      );
    }
    return item.localThumb;
  }

  private indexOf(key: number): number {
    return this.items.findIndex((i) => i.key === key);
  }

  private move(key: number, to: number): void {
    const from = this.indexOf(key);
    if (from < 0 || to < 0 || to >= this.items.length || from === to) return;
    const items = [...this.items];
    const [item] = items.splice(from, 1);
    if (!item) return;
    items.splice(to, 0, item);
    this.items = items;
    this.announcement =
      to === 0
        ? `Picture moved to position 1. It is now the tile.`
        : `Picture moved to position ${to + 1} of ${items.length}.`;
    if (this.error) this.error = this.check();
  }

  private removeItem(key: number): void {
    const i = this.indexOf(key);
    const item = this.items[i];
    if (!item) return;
    this.dispose(item);
    this.items = this.items.filter((x) => x.key !== key);
    this.announcement =
      i === 0 && this.items.length > 0
        ? 'Picture removed. The next picture is now the tile.'
        : 'Picture removed.';
    if (this.error) this.error = this.check();
    // Keep focus in the island.
    void this.updateComplete.then(() => {
      this.querySelector<HTMLElement>(`#${this.controlId}`)?.focus();
    });
  }

  // --- Adding ------------------------------------------------------------------------------------

  private get cropDialog(): BaldosaCropDialog | null {
    return this.querySelector('baldosa-crop-dialog');
  }

  private openPicker(replaceKey: number | null): void {
    this.replaceKey = replaceKey;
    const input = this.querySelector<HTMLInputElement>('input[type="file"]');
    if (!input) return;
    input.multiple = replaceKey === null;
    input.value = '';
    input.click();
  }

  /** Adds (or, with `replaceKey`, replaces one picture with) the given files, one crop at a time. */
  async addFiles(files: readonly File[], replaceKey: number | null = null): Promise<void> {
    if (this.preparing || files.length === 0) return;
    this.notice = null;
    const room = replaceKey !== null ? 1 : this.maxItems - this.items.length;
    if (room <= 0) {
      this.notice = `Up to ${this.maxItems} pictures. Remove one to add another.`;
      return;
    }
    const picked = files.slice(0, room);
    if (files.length > room) {
      this.notice = `Only ${room} more ${room === 1 ? 'picture fits' : 'pictures fit'} (up to ${this.maxItems}).`;
    }
    this.preparing = true;
    try {
      for (const file of picked) {
        const target = replaceKey !== null ? this.indexOf(replaceKey) : this.items.length;
        const ok = await this.addOne(file, target, replaceKey);
        if (!ok && replaceKey !== null) break;
      }
    } finally {
      this.preparing = false;
    }
  }

  private async addOne(file: File, position: number, replaceKey: number | null): Promise<boolean> {
    const rules = this.rules;
    const sniffed = sniffImageType(await headBytes(file, SNIFF_BYTES));
    const contentType = contentTypeOf(file, sniffed);
    const fileError = checkFile(file, contentType, rules);
    if (fileError) {
      this.notice = `${file.name}: ${fileError}`;
      return false;
    }
    let decoded: Decoded;
    try {
      decoded = await (this.services.decode ?? decodeImage)(file);
    } catch {
      this.notice = `${file.name}: This file isn't a supported picture. Use ${formatTypes(rules.acceptedTypes)}.`;
      return false;
    }
    let blob: Blob = file;
    let uploadType = contentType;
    try {
      const dims = checkDimensions(decoded.width, decoded.height, rules);
      if (!dims.ok) {
        this.notice = `${file.name}: ${dims.message}`;
        return false;
      }
      if (dims.scale < 1) {
        const small = await downscale(decoded, dims.width, dims.height, contentType);
        decoded.close();
        decoded = small.decoded;
        blob = small.blob;
        uploadType = small.blob.type || contentType;
        if (blob.size > rules.maxBytes) {
          this.notice = `${file.name}: This picture is too large. Up to ${formatBytes(rules.maxBytes)} per picture.`;
          return false;
        }
      }
      const crop = await this.cropDialog?.edit({
        image: decoded,
        crop: centredCrop(decoded),
        minCropPx: rules.minCropPx,
        asTile: position === 0,
        title: position === 0 ? 'Crop the tile picture' : 'Crop the picture',
      });
      if (!crop) return false;
      const local: LocalSource = {
        blob,
        contentType: uploadType,
        width: decoded.width,
        height: decoded.height,
        crop,
      };
      const thumb = await this.makeThumb(decoded, crop);
      const item: Item = {
        key: ++nextKey,
        imageId: null,
        job: null,
        state: null,
        info: null,
        localThumb: thumb,
        local,
        existing: false,
      };
      const items = [...this.items];
      if (replaceKey !== null) {
        const old = items[position];
        if (old) this.dispose(old);
        items.splice(position, 1, item);
      } else {
        items.splice(position, 0, item);
      }
      this.items = items;
      this.announcement = `Uploading picture ${position + 1}.`;
      this.launch(item, { kind: 'upload', blob, contentType: uploadType }, crop);
      return true;
    } finally {
      decoded.close();
    }
  }

  private async makeThumb(decoded: Decoded, crop: Crop): Promise<string | null> {
    try {
      return await (this.services.thumbnail ?? cropThumbnail)(decoded, crop, LOCAL_PREVIEW_PX);
    } catch {
      return null;
    }
  }

  /** Re-crop a picture picked in this session: a new image from the stored original (docs/08 §3). */
  private async recrop(key: number): Promise<void> {
    const item = this.items[this.indexOf(key)];
    const local = item?.local;
    if (!item || !local || this.preparing) return;
    this.preparing = true;
    let decoded: Decoded | null = null;
    try {
      decoded = await (this.services.decode ?? decodeImage)(local.blob);
      const crop = await this.cropDialog?.edit({
        image: decoded,
        crop: local.crop,
        minCropPx: this.rules.minCropPx,
        asTile: this.indexOf(key) === 0,
        title: 'Crop the picture again',
      });
      if (
        !crop ||
        (crop.x === local.crop.x && crop.y === local.crop.y && crop.size === local.crop.size)
      ) {
        return;
      }
      local.crop = crop;
      const thumb = await this.makeThumb(decoded, crop);
      if (item.localThumb) URL.revokeObjectURL(item.localThumb);
      item.localThumb = thumb;
      item.info = null;
      // Uploaded and accepted: ask for a re-crop. Otherwise upload again with the new crop.
      if (item.imageId !== null && item.state?.phase !== 'failed') {
        this.launch(item, { kind: 'recrop', imageId: item.imageId }, crop);
      } else {
        item.imageId = null;
        this.launch(
          item,
          { kind: 'upload', blob: local.blob, contentType: local.contentType },
          crop,
        );
      }
    } catch {
      this.notice = 'This picture could not be opened again. Remove it and add it again.';
    } finally {
      decoded?.close();
      this.preparing = false;
    }
  }

  // --- Events ------------------------------------------------------------------------------------

  private readonly onPaste = (e: ClipboardEvent): void => {
    if (!this.isConnected || this.preparing) return;
    const files = [...(e.clipboardData?.files ?? [])].filter((f) => f.type.startsWith('image/'));
    if (files.length === 0) return;
    e.preventDefault();
    void this.addFiles(files);
  };

  private readonly onFileChange = (e: Event): void => {
    const input = e.target as HTMLInputElement;
    const files = [...(input.files ?? [])];
    const replaceKey = this.replaceKey;
    this.replaceKey = null;
    input.value = '';
    void this.addFiles(files, replaceKey);
  };

  private hasFiles(e: DragEvent): boolean {
    return [...(e.dataTransfer?.types ?? [])].includes('Files');
  }

  private readonly onZoneDragOver = (e: DragEvent): void => {
    if (this.dragKey !== null || !this.hasFiles(e)) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    this.dragOver = true;
  };

  private readonly onZoneDragLeave = (e: DragEvent): void => {
    if (e.currentTarget === e.target) this.dragOver = false;
  };

  private readonly onZoneDrop = (e: DragEvent): void => {
    this.dragOver = false;
    if (this.dragKey !== null || !this.hasFiles(e)) return;
    e.preventDefault();
    void this.addFiles([...(e.dataTransfer?.files ?? [])]);
  };

  private onItemDragStart(e: DragEvent, key: number): void {
    this.dragKey = key;
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', String(key));
    }
  }

  private onItemDragOver(e: DragEvent): void {
    if (this.dragKey === null) return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'move';
  }

  private onItemDrop(e: DragEvent, index: number): void {
    const key = this.dragKey;
    this.dragKey = null;
    if (key === null) return;
    e.preventDefault();
    e.stopPropagation();
    this.move(key, index);
  }

  // --- Rendering ---------------------------------------------------------------------------------

  private statusText(item: Item): string {
    const s = item.state;
    if (!s) return '';
    switch (s.phase) {
      case 'requesting':
        return 'Preparing upload…';
      case 'uploading':
        return `Uploading ${s.total > 0 ? Math.floor((s.loaded / s.total) * 100) : 0}%`;
      case 'completing':
        return 'Sending crop…';
      case 'processing':
        if (item.existing && !item.info && item.job?.source.kind === 'existing') {
          return s.slow ? 'Still processing. Check again in a moment.' : 'Loading…';
        }
        return s.slow ? 'Taking longer than usual.' : 'Processing…';
      case 'ready':
        return '';
      case 'failed':
        return s.error ?? 'Could not upload.';
      case 'cancelled':
        return 'Upload cancelled.';
    }
  }

  private renderItem(item: Item, index: number) {
    const s = item.state;
    const phase = s?.phase ?? 'ready';
    const inFlight = IN_FLIGHT.has(phase);
    const label = `Picture ${index + 1}${index === 0 ? ' (tile)' : ''}`;
    const thumb = this.urlOf(item, THUMB_CSS_PX);
    const status = this.statusText(item);
    const n = this.items.length;
    return html`<li
      class="iu-item ${phase}"
      draggable="true"
      aria-label=${label}
      @dragstart=${(e: DragEvent) => {
        this.onItemDragStart(e, item.key);
      }}
      @dragover=${(e: DragEvent) => {
        this.onItemDragOver(e);
      }}
      @drop=${(e: DragEvent) => {
        this.onItemDrop(e, index);
      }}
      @dragend=${() => {
        this.dragKey = null;
      }}
    >
      <div
        class="iu-thumb"
        style=${styleMap({ backgroundColor: item.info?.accent ?? 'var(--muted)' })}
      >
        ${thumb ? html`<img src=${thumb} alt="" decoding="async" />` : nothing}
        ${
          phase === 'processing' || phase === 'requesting' || phase === 'completing'
            ? html`<span class="iu-busy"><span class="spinner" aria-hidden="true"></span></span>`
            : nothing
        }
      </div>
      <div class="iu-meta">
        <span class="iu-name">
          Picture ${index + 1}
          ${index === 0 ? html`<span class=${badgeVariants({ variant: 'info' })}>Tile</span>` : nothing}
        </span>
        ${
          status !== ''
            ? html`<span
                class="iu-status ${phase === 'failed' ? 'tone-danger' : 'tone-secondary'}"
                role=${phase === 'failed' ? 'alert' : nothing}
                >${status}</span
              >`
            : nothing
        }
        ${
          phase === 'uploading' && s
            ? html`<progress
                max=${Math.max(1, s.total)}
                value=${s.loaded}
                aria-label=${`Uploading picture ${index + 1}`}
              ></progress>`
            : nothing
        }
      </div>
      <div class="iu-actions">
        <button
          type="button"
          class=${ICON_BUTTON}
          aria-label=${`Move picture ${index + 1} earlier`}
          title="Move earlier"
          ?disabled=${index === 0}
          @click=${() => {
            this.move(item.key, index - 1);
          }}
        >
          <span aria-hidden="true">↑</span>
        </button>
        <button
          type="button"
          class=${ICON_BUTTON}
          aria-label=${`Move picture ${index + 1} later`}
          title="Move later"
          ?disabled=${index === n - 1}
          @click=${() => {
            this.move(item.key, index + 1);
          }}
        >
          <span aria-hidden="true">↓</span>
        </button>
        ${
          item.local
            ? html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Crop picture ${index + 1} again`}
                title="Crop again"
                ?disabled=${inFlight || this.preparing}
                @click=${() => void this.recrop(item.key)}
              >
                ${iconSvg('edit')}
              </button>`
            : html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Replace picture ${index + 1}`}
                title="Replace"
                ?disabled=${this.preparing}
                @click=${() => {
                  this.openPicker(item.key);
                }}
              >
                ${iconSvg('image')}
              </button>`
        }
        ${
          phase === 'failed' && s?.retryable
            ? html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Retry picture ${index + 1}`}
                title="Retry"
                @click=${() => void item.job?.retry()}
              >
                ${iconSvg('refresh')}
              </button>`
            : nothing
        }
        ${
          phase === 'processing' && s?.slow
            ? html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Check picture ${index + 1} again`}
                title="Check again"
                @click=${() => void item.job?.checkAgain()}
              >
                ${iconSvg('refresh')}
              </button>`
            : nothing
        }
        ${
          inFlight
            ? html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Cancel uploading picture ${index + 1}`}
                title="Cancel upload"
                @click=${() => {
                  this.removeItem(item.key);
                }}
              >
                ${iconSvg('close')}
              </button>`
            : html`<button
                type="button"
                class=${ICON_BUTTON}
                aria-label=${`Remove picture ${index + 1}`}
                title="Remove"
                @click=${() => {
                  this.removeItem(item.key);
                }}
              >
                ${iconSvg('delete')}
              </button>`
        }
      </div>
    </li>`;
  }

  override render() {
    const p = this.props;
    const full = this.items.length >= this.maxItems;
    const types = Array.isArray(p.accepted_types) ? p.accepted_types : [];
    const help = `${formatTypes(types)}, up to ${formatBytes(p.max_bytes)} each, at least ${p.min_crop_px} px on the shorter side. The first picture is the tile; drag or use the arrows to reorder.`;
    return html`<div
      class="field image-upload ${this.dragOver ? 'drag-over' : ''}"
      role="group"
      aria-labelledby=${this.labelId}
      aria-describedby=${this.describedBy(help)}
      @dragover=${this.onZoneDragOver}
      @dragleave=${this.onZoneDragLeave}
      @drop=${this.onZoneDrop}
    >
      <div class="iu-head">
        <span class="label" id=${this.labelId}>${p.label}</span>
        <span class="iu-count">${this.items.length} of ${this.maxItems}</span>
      </div>
      ${
        this.items.length > 0
          ? html`<ol class="iu-list">
              ${this.items.map((item, i) => this.renderItem(item, i))}
            </ol>`
          : nothing
      }
      <div class="iu-add">
        <button
          type="button"
          id=${this.controlId}
          class=${buttonVariants({ variant: 'outline' })}
          ?disabled=${full || this.preparing}
          aria-invalid=${this.error ? 'true' : nothing}
          @click=${() => {
            this.openPicker(null);
          }}
        >
          ${iconSvg('add')}<span
            >${this.items.length === 0 ? 'Add a picture' : 'Add another picture'}</span
          >
        </button>
        <span class="iu-drop-hint">or drop or paste one here</span>
      </div>
      <input
        type="file"
        class="sr-only"
        tabindex="-1"
        aria-hidden="true"
        accept=${types.join(',')}
        multiple
        @change=${this.onFileChange}
      />
      ${this.messages(help)}
      ${this.notice ? html`<p class="field-error" role="alert">${this.notice}</p>` : nothing}
      <p class="sr-only" aria-live="polite">${this.announcement}</p>
      <baldosa-crop-dialog></baldosa-crop-dialog>
    </div>`;
  }
}

if (!customElements.get('baldosa-image-upload')) {
  customElements.define('baldosa-image-upload', BaldosaImageUpload);
}

declare global {
  interface HTMLElementTagNameMap {
    'baldosa-image-upload': BaldosaImageUpload;
  }
}

/** Island renderer for the registry. */
export function imageUploadIsland(services: ImageUploadServices): IslandRenderer {
  return (node, ctx) =>
    node.island === 'image_upload'
      ? html`<baldosa-image-upload
          .node=${node.props}
          .ctx=${ctx}
          .services=${services}
        ></baldosa-image-upload>`
      : null;
}
