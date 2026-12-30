/**
 * The read-only wall: ties together the camera, input, `world.json` polling, the chunk cache, the
 * image loader and the WebGL2 renderer (tiles/docs/grid-and-rendering.md §6, §7). Renders only when
 * dirty — a gesture, inertia or animation, a new chunk, a new image, a resize.
 *
 * All public data comes from `config.cdn_base_url` (ADR-0011); the API is only asked for
 * `/v1/config`, by the shell, before the wall is created.
 */
import type { ClientConfig } from '../config';
import { planImageLevels } from './atlas';
import { CameraController } from './camera';
import { ChunkStore, type ChunkEntry } from './chunks';
import { imageObjectKey, variantPx, type ChunkTile, type WorldDoc } from './docs';
import { busiestView, nearestFree } from './free';
import { ImageLoader, decodeImageBitmap, type ImageRequest } from './images';
import { WallInput } from './input';
import { LodSelector } from './lod';
import {
  canonical,
  chunkKey,
  chunkOf,
  hitTest,
  parseChunkKey,
  visibleChunks,
  visibleTiles,
  worldHeight,
  worldWidth,
  type Bounds,
  type Camera,
  type ChunkDraw,
  type Tile,
} from './math';
import { hexToRgbFloat } from './gl';
import {
  GridRenderer,
  MAX_IMAGE_LEVEL,
  TAKEN_TILE_COLOUR,
  type ColourDraw,
  type LiftInput,
} from './renderer';
import {
  TAP_ZOOM_DP,
  TAP_ZOOM_REPEAT_MS,
  firstViewScale,
  nudgeInto,
  summariseFrameTimes,
  tapOpens,
} from './view';
import { WorldSource } from './world-source';

/** How often (at most) the wanted chunk / image sets are recomputed while the camera moves. */
export const WANTED_THROTTLE_MS = 100;
/** Duration of a `grid_focus` flight. */
export const FOCUS_FLIGHT_MS = 450;
/** `grid_focus` `overview`: this fraction of the L1 threshold, so only colours (L0) are drawn. */
export const OVERVIEW_THRESHOLD_FRACTION = 0.5;
/** How often `tileAt` polls while the tile's chunk loads. */
const TILE_POLL_MS = 50;

/** The tile under a finger, and the one everything is about. */
export const HOVER_SCALE = 1.04;
export const SPOT_SCALE = 1.06;
/** Tiles this large (dp) at least when one is in the spotlight. */
export const SPOT_ZOOM_DP = 96;
/** How bright the rest of the wall stays: beside an open tile, and while there is something to decide. */
export const DIM_TILE = 0.42;
export const DIM_DECISION = 0.25;
/** The lights go down, and come back up more slowly. */
export const DIM_MS = 240;
export const BRIGHTEN_MS = 600;
/** The ring and glow arrive. */
const SPOT_MS = 180;
const CELEBRATE_MS = 900;
/** How often, and for how long, the wall asks for a picture that was just put up. */
const STAND_IN_POLL_MS = 2000;
const STAND_IN_MS = 60_000;
/** A sheet covers at most this share of the wall, as far as the camera is concerned. */
const MAX_COVERED = 0.65;
/** How long the first view waits for the chunks it is chosen from. */
export const FIRST_VIEW_WAIT_MS = 1500;
/** Chunks looked at for the first view, nearest the origin. */
const FIRST_VIEW_CHUNKS = 25;

/** What the wall is about right now, besides a selected tile. */
export interface Spotlight {
  readonly tile: Tile;
  /** Brightness of the rest, 0 … 1. */
  readonly dim: number;
  /** Larger than its place. */
  readonly raised?: boolean;
  /** A picture nobody else sees yet (`setDraft`), instead of what the wall has there. */
  readonly draft?: boolean;
  /** The tile is free: draw the plus. */
  readonly offered?: boolean;
  /** Without the glow around the ring. */
  readonly quiet?: boolean;
}

/** `grid_focus` zoom levels (bui/docs/server-driven-ui.md §4.3). */
export type FocusZoom = 'overview' | 'medium' | 'close';

export interface TileSelection {
  /** Canonical tile coordinates. */
  readonly x: number;
  readonly y: number;
  /** The published tile, or `null` for an empty tile (or one whose chunk is not loaded yet). */
  readonly tile: ChunkTile | null;
}

export interface WallOptions {
  readonly canvas: HTMLCanvasElement;
  readonly config: ClientConfig;
  readonly fetchFn: typeof fetch;
  /** The selected tile changed (tap, deep link, Escape). `byUser` is false for programmatic changes. */
  readonly onSelect?: (selection: TileSelection | null, byUser: boolean) => void;
  /** A tap, before the wall acts on it; `true` when it is used up (it closed a sheet over the wall). */
  readonly onTap?: () => boolean;
  /** The centre tile or the zoom (tile size in whole dp) changed. */
  readonly onViewChange?: (centre: Tile, zoomDp: number) => void;
  /** A user-facing status line (e.g. the wall could not be loaded), or `null` when all is well. */
  readonly onStatus?: (message: string | null) => void;
  /** Whether the picture of this listing stays hidden here: its tile shows its colour only. */
  readonly isHidden?: (listing: string) => boolean;
}

export interface FrameStats {
  readonly lod: number | null;
  readonly chunksDrawn: number;
  readonly imagesDrawn: number;
}

export type CreateWallResult = { ok: true; wall: Wall } | { ok: false; reason: string };

export class Wall {
  readonly camera: CameraController;
  private readonly lod: LodSelector;
  private readonly chunks: ChunkStore;
  private readonly images: ImageLoader<ImageBitmap>;
  private readonly worldSource: WorldSource;
  private readonly input: WallInput;
  private world: WorldDoc | null = null;
  private cssSize = { width: 0, height: 0 };
  private dpr = 1;
  private frameHandle: number | null = null;
  private wantedTimer: ReturnType<typeof setTimeout> | null = null;
  private selected: Tile | null = null;
  /** Where the pointer hovers or a finger rests (dp), if anywhere. */
  /** What the shell put in the spotlight; else the selected tile is in it. */
  private spotlight: Spotlight | null = null;
  /** The spotlight last drawn, how far it has come (0 … 1) and its glow's own time. */
  private spot: { light: Spotlight; amount: number } | null = null;
  private glowFrom: number | null = null;
  private dimNow = 1;
  private spotTime: number | null = null;
  private draftKey: string | null = null;
  /** The draft being decoded. It stays set when that fails, so that nothing tries in every frame. */
  private draftLoading: string | null = null;
  private drafts = 0;
  /** A tile just bought, showing the draft until the bucket has its picture (`keepUp`). */
  private standIn: { readonly tile: Tile; readonly key: string } | null = null;
  private draftImage: (() => Promise<ImageBitmap>) | null = null;
  /** What covers the wall (dp): a sheet at the bottom, a panel at the right. */
  private insets = { right: 0, bottom: 0 };
  private touched = false;
  private hoverPoint: { x: number; y: number } | null = null;
  /** The tile the arrow keys are on, until the pointer moves or the keyboard goes elsewhere. */
  private cursor: Tile | null = null;
  /** The tile lifting (or settling back), and how far: 0 flat … 1 lifted. */
  private liftTile: Tile | null = null;
  private liftAmount = 0;
  private liftTime: number | null = null;
  /** A deep link waiting for the first `world.json`. */
  private pendingTarget: { tile: Tile; select: boolean; zoomDp: number | null } | null = null;
  private lastCentre: Tile | null = null;
  private lastZoomDp: number | null = null;
  /** Zoom (dp per tile) asked for before the first view could be laid out, e.g. by a deep link. */
  private requestedZoomDp: number | null = null;
  private lastStats: FrameStats = { lod: null, chunksDrawn: 0, imagesDrawn: 0 };
  private initialScaleApplied = false;
  /** When a tap last zoomed in (`performance.now()`). */
  private tapZoomedAt = Number.NEGATIVE_INFINITY;
  /** When `onTap` last used a tap up. */
  private tapUsedAt = Number.NEGATIVE_INFINITY;
  private disposed = false;
  /** Chunk versions announced by `ActionResult.published`, ahead of `world.json` (`"cx,cy"` → version). */
  private readonly published = new Map<string, number>();

  static create(opts: WallOptions): CreateWallResult {
    const result = GridRenderer.create(
      opts.canvas,
      opts.config.grid.chunk_size,
      opts.config.limits.images.variant_sizes_px,
    );
    if (!result.ok) return result;
    return { ok: true, wall: new Wall(opts, result.renderer) };
  }

  private constructor(
    private readonly opts: WallOptions,
    readonly renderer: GridRenderer,
  ) {
    const grid = opts.config.grid;
    const cdn = opts.config.cdn_base_url;
    this.camera = new CameraController(grid);
    this.lod = new LodSelector({
      thresholds_px: grid.lod_thresholds_px.slice(0, MAX_IMAGE_LEVEL),
      hysteresis_percent: grid.lod_hysteresis_percent,
    });
    this.chunks = new ChunkStore({
      fetchFn: opts.fetchFn,
      cdnBaseUrl: cdn,
      chunkSize: grid.chunk_size,
      onLoaded: () => {
        this.requestFrame();
        this.scheduleWanted();
      },
      onEvict: (entry: ChunkEntry) => {
        renderer.releaseChunk(entry.key);
      },
      onError: (key, err, retryInMs) => {
        console.warn(`tiles: chunk ${key} failed to load`, err);
        // Nothing else would ask again while the camera rests.
        setTimeout(() => {
          this.scheduleWanted();
        }, retryInMs);
      },
    });
    this.images = new ImageLoader<ImageBitmap>({
      fetchFn: opts.fetchFn,
      decode: decodeImageBitmap,
      isCached: (key) => renderer.hasImage(levelOfKey(key), key),
      onLoaded: (key, bitmap) => {
        renderer.queueUpload(levelOfKey(key), key, bitmap);
        this.requestFrame();
      },
    });
    this.worldSource = new WorldSource({
      fetchFn: opts.fetchFn,
      cdnBaseUrl: cdn,
      onWorld: (doc) => {
        this.setWorld(doc);
      },
      onError: (err) => {
        console.warn('tiles: world.json failed to load', err);
        if (!this.world) this.opts.onStatus?.('The wall could not be loaded. Retrying shortly…');
      },
    });
    this.input = new WallInput(opts.canvas, this.camera, {
      onChange: () => {
        this.touched = true;
        this.requestFrame();
      },
      onTap: (x, y) => {
        this.handleTap(x, y);
      },
      onEscape: () => {
        this.select(null, true);
      },
      onHover: (point) => {
        this.hoverPoint = point;
        if (point) this.cursor = null;
        this.requestFrame();
      },
      onStep: (dx, dy) => this.step(dx, dy),
      onEnter: () => this.openCursor(),
      onBlur: () => {
        this.cursor = null;
        this.requestFrame();
      },
    });
    renderer.onRestored = () => {
      this.images.cancelAll();
      void this.uploadDraft();
      this.requestFrame();
      this.scheduleWanted();
    };
  }

  get bounds(): Bounds | null {
    return this.world?.bounds ?? null;
  }

  get stats(): FrameStats {
    return this.lastStats;
  }

  get selection(): Tile | null {
    return this.selected;
  }

  /** Starts reading `world.json` (now, on focus, and periodically). */
  start(): Promise<void> {
    return this.worldSource.start();
  }

  /** Re-reads `world.json` now. */
  refreshWorld(): Promise<void> {
    return this.worldSource.refresh();
  }

  /** Whether somebody moved the wall. */
  get moved(): boolean {
    return this.touched;
  }

  /** A finger or the mouse button is down on the wall. */
  get dragging(): boolean {
    return this.input.active;
  }

  /** Whether everything in view has arrived. */
  get settled(): boolean {
    return (
      this.world !== null &&
      this.chunks.pendingCount === 0 &&
      this.images.activeCount === 0 &&
      this.images.queuedCount === 0 &&
      this.renderer.pendingUploads === 0
    );
  }

  /** What covers the wall, so that a tile it flies to is seen. */
  setInsets(insets: { readonly right: number; readonly bottom: number }): void {
    // A sheet pulled all the way up covers everything: nothing to make room for.
    const bottom = Math.min(insets.bottom, this.cssSize.height * MAX_COVERED);
    const moved =
      Math.abs(bottom - this.insets.bottom) + Math.abs(insets.right - this.insets.right);
    this.insets = { right: insets.right, bottom };
    const light = this.lightNow();
    if (light && moved > 1 && this.camera.viewportSize.width > 1) this.show(light.tile);
  }

  /** Larger or smaller around the middle of what is not covered. */
  zoomBy(factor: number): void {
    const { width, height } = this.cssSize;
    this.camera.animateZoom(
      factor,
      (width - this.insets.right) / 2,
      (height - this.insets.bottom) / 2,
      performance.now(),
    );
    this.touched = true;
    this.requestFrame();
    this.scheduleWanted();
  }

  /** The tile under a point of the wall (dp from its top left). */
  tileUnder(x: number, y: number): Tile | null {
    const bounds = this.world?.bounds;
    if (!bounds || !(this.cssSize.width > 0)) return null;
    const hit = hitTest(bounds, this.camera.camera, this.cssSize, x, y);
    return { x: hit.x, y: hit.y };
  }

  /** The keyboard goes one tile further, from the open tile or the middle of the view. */
  private step(dx: number, dy: number): boolean {
    const bounds = this.world?.bounds;
    const camera = this.camera.target;
    if (!bounds || !tapOpens(camera.scale)) return false;
    const from =
      this.cursor ??
      this.selected ??
      canonical(
        bounds,
        Math.floor(camera.x - this.insets.right / 2 / camera.scale) - dx,
        Math.floor(camera.y - this.insets.bottom / 2 / camera.scale) - dy,
      );
    this.cursor = canonical(bounds, from.x + dx, from.y + dy);
    this.hoverPoint = null;
    this.touched = true;
    const by = nudgeInto(this.nearestRel(bounds, camera, this.cursor), camera.scale, this.cssSize, {
      top: CURSOR_TOP_DP,
      left: CURSOR_EDGE_DP,
      right: this.insets.right + CURSOR_EDGE_DP,
      bottom: this.insets.bottom + CURSOR_EDGE_DP,
    });
    if (by.x !== 0 || by.y !== 0)
      this.camera.animateTo(
        { x: camera.x + by.x, y: camera.y + by.y, scale: camera.scale },
        performance.now(),
      );
    this.requestFrame();
    this.scheduleWanted();
    return true;
  }

  /** Enter: what a tap on it does. */
  private openCursor(): boolean {
    const tile = this.cursor;
    if (!tile) return false;
    if (this.opts.onTap?.()) return true;
    this.cursor = null;
    this.select(tile, true);
    return true;
  }

  /** Puts one tile in the spotlight, or gives it back to the selected tile. */
  setSpotlight(light: Spotlight | null): void {
    this.spotlight = light;
    this.requestFrame();
  }

  /** The gold ring lights up once more: the picture is on the wall. */
  celebrate(): void {
    this.glowFrom = performance.now();
    this.requestFrame();
  }

  /** The picture `Spotlight.draft` shows (square; `null`: none). */
  setDraft(image: (() => Promise<ImageBitmap>) | null): void {
    this.draftImage = image;
    this.draftKey = image ? `draft-${(this.drafts += 1)}` : null;
    void this.uploadDraft();
  }

  /** The same draft, framed differently: the old look stays until the new one is there. */
  async redrawDraft(image: () => Promise<ImageBitmap>): Promise<void> {
    if (!this.draftKey) {
      this.setDraft(image);
      return;
    }
    this.draftImage = image;
    await this.uploadDraft();
  }

  /**
   * The draft is on the wall now: it stays on `tile` for whoever put it up until the published picture is
   * here, which takes the server a few seconds. Asks for it more often than the wall usually does.
   */
  keepUp(tile: Tile): void {
    const bounds = this.world?.bounds;
    if (!bounds || !this.draftKey) return;
    const standIn = { tile: canonical(bounds, tile.x, tile.y), key: this.draftKey };
    this.standIn = standIn;
    const end = performance.now() + STAND_IN_MS;
    const ask = (): void => {
      if (this.disposed || this.standIn !== standIn || performance.now() > end) return;
      void this.refreshWorld();
      setTimeout(ask, STAND_IN_POLL_MS);
    };
    ask();
  }

  /** Draws the stand-in, until the real picture can be drawn. */
  private drawStandIn(bounds: Bounds, camera: Camera, lod: number): void {
    const s = this.standIn;
    if (!s || lod === 0) return;
    const image = this.chunks.tileAt(s.tile.x, s.tile.y)?.image;
    if (
      image !== undefined &&
      imageLevels(image, lod).some((l) => this.renderer.hasImage(l.level, l.key))
    ) {
      this.standIn = null;
      return;
    }
    if (s.key === this.draftKey) this.keepDraft();
    const at = this.nearestRel(bounds, camera, s.tile);
    this.drawBestImage(s.key, lod, at.x, at.y);
  }

  private get draftLevel(): number {
    return Math.min(MAX_IMAGE_LEVEL, this.opts.config.limits.images.variant_sizes_px.length);
  }

  /** Other pictures may have taken its place on the GPU while it was not drawn: puts it back. */
  private keepDraft(): void {
    const key = this.draftKey;
    // A lost context keeps nothing; the draft goes back when it is restored.
    if (!key || this.draftLoading === key || this.renderer.lost) return;
    if (!this.renderer.hasImage(this.draftLevel, imageKey(key, this.draftLevel)))
      void this.uploadDraft();
  }

  private async uploadDraft(): Promise<void> {
    const key = this.draftKey;
    const level = this.draftLevel;
    if (!key || !this.draftImage) return;
    this.draftLoading = key;
    await this.draftImage().then(
      (bitmap) => {
        if (this.draftLoading === key) this.draftLoading = null;
        if (this.disposed || key !== this.draftKey) bitmap.close();
        else this.renderer.queueUpload(level, imageKey(key, level), bitmap);
        this.requestFrame();
      },
      (err: unknown) => {
        if (this.draftLoading === key) this.draftLoading = null;
        console.warn('tiles: the draft could not be drawn', err);
      },
    );
  }

  /** The edge (px) the draft's bitmap must have. */
  get draftPx(): number {
    const sizes = this.opts.config.limits.images.variant_sizes_px;
    return variantPx(sizes, Math.min(MAX_IMAGE_LEVEL, sizes.length));
  }

  /** Flies to a tile so that it stands in the middle of what is not covered, large enough to see. */
  show(tile: Tile): void {
    const world = this.world;
    if (!world) {
      this.pendingTarget = { tile, select: false, zoomDp: null };
      return;
    }
    const scale = Math.max(this.camera.target.scale, SPOT_ZOOM_DP);
    this.camera.animateTo(this.framed(tile, scale), performance.now(), FOCUS_FLIGHT_MS);
    this.requestFrame();
    this.scheduleWanted();
  }

  /** The camera that has the copy of `tile` nearest to it in the middle of the uncovered wall. */
  private framed(tile: Tile, scale: number): Camera {
    const bounds = this.world?.bounds;
    const camera = this.camera.camera;
    const rel = bounds
      ? this.nearestRel(bounds, camera, canonical(bounds, tile.x, tile.y))
      : { x: tile.x - camera.x, y: tile.y - camera.y };
    return {
      x: camera.x + rel.x + 0.5 + this.insets.right / 2 / scale,
      y: camera.y + rel.y + 0.5 + this.insets.bottom / 2 / scale,
      scale,
    };
  }

  /** `true` free, `false` not, `null` while its chunk is not here. */
  isFree(tile: Tile): boolean | null {
    const world = this.world;
    if (!world) return null;
    const c = canonical(world.bounds, tile.x, tile.y);
    const key = chunkOf(c.x, c.y, this.chunks.chunkSize).key;
    if (this.chunks.versionOf(key) === undefined) return true;
    if (!this.chunks.isCurrent(key)) return null;
    return this.chunks.tileAt(c.x, c.y) === undefined && !this.chunks.isTaken(c.x, c.y);
  }

  /** The free tile nearest `from` (the middle of the view when absent), as far as is loaded. */
  findFree(
    from: Tile | null,
    opts: { readonly skip?: ReadonlySet<string>; readonly maxSteps?: number } = {},
  ): Tile | null {
    const world = this.world;
    if (!world) return null;
    const { x, y } = this.camera.camera;
    const at = from ?? { x: Math.floor(x), y: Math.floor(y) };
    return nearestFree(world.bounds, at, (t) => this.isFree(t), opts);
  }

  /** The first view: where most pictures are, with a free tile among them. */
  private async goToBusiest(world: WorldDoc): Promise<void> {
    const keys = Object.keys(world.chunks)
      .map((key) => ({ key, pos: parseChunkKey(key) }))
      .flatMap(({ key, pos }) => (pos ? [{ key, d: pos.cx * pos.cx + pos.cy * pos.cy }] : []))
      .sort((a, b) => a.d - b.d)
      .slice(0, FIRST_VIEW_CHUNKS)
      .map((c) => c.key);
    const end = performance.now() + FIRST_VIEW_WAIT_MS;
    while (keys.some((k) => !this.chunks.isCurrent(k)) && performance.now() < end) {
      if (this.disposed) return;
      this.chunks.request(keys);
      await new Promise((resolve) => setTimeout(resolve, TILE_POLL_MS));
    }
    if (this.disposed || this.touched || this.selected || this.spotlight) return;
    const size = this.chunks.chunkSize;
    const taken: Tile[] = [];
    for (const key of keys) {
      const entry = this.chunks.get(key);
      const pos = parseChunkKey(key);
      if (!entry || !pos) continue;
      for (const local of [...entry.byLocal.keys(), ...entry.taken]) {
        taken.push({
          x: pos.cx * size + (local % size),
          y: pos.cy * size + Math.floor(local / size),
        });
      }
    }
    const scale = this.camera.camera.scale;
    const best = busiestView(
      world.bounds,
      taken,
      Math.max(1, Math.floor(this.cssSize.width / scale)),
      Math.max(1, Math.floor(this.cssSize.height / scale)),
    );
    if (!best) return;
    this.camera.jumpTo({ x: best.x + 0.5, y: best.y + 0.5, scale });
    this.requestFrame();
    this.scheduleWanted();
  }

  /** `world.json` `bui_baseline` (the BUI version of pre-built public screens), once loaded. */
  get buiBaseline(): string | null {
    return this.world?.bui_baseline ?? null;
  }

  /**
   * Chunk versions just published (`ActionResult.published`, keys `chunk:{cx},{cy}`): fetched at once
   * instead of waiting for `world.json`, which may lag by its cache lifetime.
   */
  applyPublished(versions: Readonly<Record<string, number>>): void {
    for (const [k, v] of Object.entries(versions)) {
      if (!k.startsWith('chunk:') || !Number.isSafeInteger(v)) continue;
      const pos = parseChunkKey(k.slice('chunk:'.length));
      if (!pos) continue;
      const key = chunkKey(pos.cx, pos.cy);
      this.published.set(key, Math.max(v, this.published.get(key) ?? v));
    }
    // Re-read `world.json` too: an action may also have changed bounds or emptied other chunks.
    void this.worldSource.refresh();
    if (!this.world) return;
    this.chunks.setWorld(this.withPublished(this.world));
    this.scheduleWanted();
  }

  /**
   * The published tile at `tile` once its chunk has loaded: `null` for an empty tile, `undefined` if
   * the world or chunk did not load within `timeoutMs`.
   */
  async tileAt(tile: Tile, timeoutMs: number): Promise<ChunkTile | null | undefined> {
    const end = performance.now() + timeoutMs;
    for (;;) {
      const world = this.world;
      if (world) {
        const c = canonical(world.bounds, tile.x, tile.y);
        const key = chunkOf(c.x, c.y, this.chunks.chunkSize).key;
        if (this.chunks.versionOf(key) === undefined) return null;
        // Wait for the published version (e.g. just announced by `ActionResult.published`), so a
        // freshly rented or edited tile is not shown from the older chunk.
        if (this.chunks.isCurrent(key)) return this.chunks.tileAt(c.x, c.y) ?? null;
        if (performance.now() > end && this.chunks.get(key)) {
          return this.chunks.tileAt(c.x, c.y) ?? null;
        }
      }
      if (this.disposed || performance.now() > end) return undefined;
      await new Promise((resolve) => setTimeout(resolve, TILE_POLL_MS));
    }
  }

  /** Whether a tile that shows nothing is not free either, by the chunk that is loaded. */
  isTaken(tile: Tile): boolean {
    if (!this.world) return false;
    const c = canonical(this.world.bounds, tile.x, tile.y);
    return this.chunks.isTaken(c.x, c.y);
  }

  /**
   * Flies the camera to a tile (`grid_focus`): `overview` shows colours only, `medium` the first-view
   * scale, `close` the largest picture level; without `zoom` the current zoom is kept.
   */
  focus(tile: Tile, zoom: FocusZoom | null): void {
    const world = this.world;
    if (!world) {
      this.pendingTarget = { tile, select: false, zoomDp: null };
      return;
    }
    const c = canonical(world.bounds, tile.x, tile.y);
    const t = this.opts.config.grid.lod_thresholds_px;
    let scale = this.camera.target.scale;
    if (zoom === 'overview') scale = ((t[0] ?? 1) * OVERVIEW_THRESHOLD_FRACTION) / this.dpr;
    else if (zoom === 'medium') scale = firstViewScale(this.cssSize.width);
    else if (zoom === 'close') scale = this.camera.zoomRange.max;
    this.camera.animateTo(this.framed(c, scale), performance.now(), FOCUS_FLIGHT_MS);
    this.requestFrame();
    this.scheduleWanted();
  }

  dispose(): void {
    this.disposed = true;
    if (this.frameHandle !== null) cancelAnimationFrame(this.frameHandle);
    this.frameHandle = null;
    if (this.wantedTimer !== null) clearTimeout(this.wantedTimer);
    this.worldSource.stop();
    this.images.cancelAll();
    this.input.dispose();
    this.renderer.dispose();
  }

  /** Sizes the canvas: CSS size in dp, device pixel ratio and the exact drawing-buffer size. */
  setSize(
    cssWidth: number,
    cssHeight: number,
    dpr: number,
    bufferWidth: number,
    bufferHeight: number,
  ): void {
    this.cssSize = { width: cssWidth, height: cssHeight };
    this.dpr = dpr > 0 ? dpr : 1;
    this.renderer.resize(bufferWidth, bufferHeight);
    this.camera.setViewport(this.cssSize);
    this.applyInitialScale();
    this.requestFrame();
    this.scheduleWanted();
  }

  /** Current zoom: tile size in whole dp. */
  get zoomDp(): number {
    return Math.round(this.camera.camera.scale);
  }

  /**
   * Centres the camera on a tile (as written; canonicalised with the bounds) and optionally selects
   * it. `zoomDp` (tile size in dp, e.g. from a deep link) also sets the zoom, clamped to the limits.
   */
  goTo(tile: Tile, select: boolean, animate = false, zoomDp: number | null = null): void {
    if (!this.world) {
      this.pendingTarget = { tile, select, zoomDp };
      return;
    }
    if (zoomDp !== null && !this.initialScaleApplied) this.requestedZoomDp = zoomDp;
    const c = canonical(this.world.bounds, tile.x, tile.y);
    const scale = zoomDp !== null && this.initialScaleApplied ? zoomDp : this.camera.camera.scale;
    const target: Camera = select
      ? this.framed(c, Math.max(scale, zoomDp === null ? SPOT_ZOOM_DP : 0))
      : { x: c.x + 0.5, y: c.y + 0.5, scale };
    if (animate) this.camera.animateTo(target, performance.now());
    else this.camera.jumpTo(target);
    if (select) this.select(c, false);
    this.requestFrame();
    this.scheduleWanted();
  }

  /** Selects a tile (canonicalised) or clears the selection. */
  select(tile: Tile | null, byUser: boolean): void {
    const bounds = this.world?.bounds;
    const next = tile && bounds ? canonical(bounds, tile.x, tile.y) : tile;
    const same =
      next === this.selected ||
      (next !== null &&
        this.selected !== null &&
        next.x === this.selected.x &&
        next.y === this.selected.y);
    if (same) return;
    this.selected = next;
    if (next && byUser) this.show(next);
    this.requestFrame();
    this.opts.onSelect?.(
      next ? { ...next, tile: this.chunks.tileAt(next.x, next.y) ?? null } : null,
      byUser,
    );
  }

  /** Schedules one frame (at most one is ever pending). */
  requestFrame(): void {
    if (this.frameHandle !== null || this.disposed) return;
    this.frameHandle = requestAnimationFrame((now) => {
      this.frameHandle = null;
      this.frame(now);
    });
  }

  /**
   * Draws `frames` frames back to back along a scripted pan-and-zoom path (from the whole world to
   * deep zoom and back), waiting for the GPU after each. Profiling only (`?bench=N`).
   */
  async benchmark(
    frames: number,
  ): Promise<ReturnType<typeof summariseFrameTimes> & Record<string, unknown>> {
    const bounds = this.world?.bounds;
    if (!bounds) throw new Error('No world loaded.');
    const { min, max } = this.camera.zoomRange;
    const samples: number[] = [];
    const intervals: number[] = [];
    const lods = new Set<number>();
    let maxImages = 0;
    let prev = 0;
    for (let i = 0; i < frames; i++) {
      const now = await new Promise<number>((resolve) => requestAnimationFrame(resolve));
      if (i > 0) intervals.push(now - prev);
      prev = now;
      const t = i / Math.max(1, frames - 1);
      // Zoom in over the first half and back out over the second; pan along a circle throughout.
      const zoomT = t < 0.5 ? t * 2 : (1 - t) * 2;
      const scale = min * Math.pow(max / min, zoomT);
      const angle = t * Math.PI * 4;
      const radius = worldWidth(bounds) / 3;
      this.camera.jumpTo({ x: Math.cos(angle) * radius, y: Math.sin(angle) * radius, scale });
      const start = performance.now();
      this.frame(now);
      this.renderer.syncGpu();
      samples.push(performance.now() - start);
      if (this.lastStats.lod !== null) lods.add(this.lastStats.lod);
      maxImages = Math.max(maxImages, this.lastStats.imagesDrawn);
      // Keep data flowing as a real session would.
      this.updateWanted();
    }
    const raf = summariseFrameTimes(intervals);
    return {
      ...summariseFrameTimes(samples),
      rafMeanMs: raf.meanMs,
      rafP95Ms: raf.p95Ms,
      lods: [...lods].sort(),
      maxImagesDrawn: maxImages,
      chunksCached: this.chunks.cachedCount,
      tiles: worldWidth(bounds) * worldHeight(bounds),
      buffer: `${this.renderer.bufferWidth}x${this.renderer.bufferHeight}`,
      dpr: this.dpr,
    };
  }

  /** Resolves once no chunk or image is loading or waiting for upload (benchmarks and tests). */
  async idle(timeoutMs: number): Promise<boolean> {
    const end = performance.now() + timeoutMs;
    for (;;) {
      this.updateWanted();
      const busy =
        this.chunks.pendingCount > 0 ||
        this.images.activeCount > 0 ||
        this.images.queuedCount > 0 ||
        this.renderer.pendingUploads > 0;
      if (!busy) return true;
      if (performance.now() > end) return false;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
  }

  private setWorld(doc: WorldDoc): void {
    const first = this.world === null;
    this.world = doc;
    this.opts.onStatus?.(null);
    this.chunks.setWorld(this.withPublished(doc));
    this.camera.setBounds(doc.bounds);
    if (first) {
      this.camera.jumpTo({ x: 0.5, y: 0.5, scale: this.camera.camera.scale });
      this.applyInitialScale();
      const target = this.pendingTarget;
      this.pendingTarget = null;
      if (target) this.goTo(target.tile, target.select, false, target.zoomDp);
      else void this.goToBusiest(doc);
    } else if (this.selected) {
      this.selected = canonical(doc.bounds, this.selected.x, this.selected.y);
    }
    this.requestFrame();
    this.scheduleWanted();
  }

  /** `doc` with newer published chunk versions applied; overrides `world.json` has caught up with are dropped. */
  private withPublished(doc: WorldDoc): WorldDoc {
    if (this.published.size === 0) return doc;
    const chunks: Record<string, number> = { ...doc.chunks };
    for (const [key, version] of [...this.published]) {
      if ((doc.chunks[key] ?? Number.NEGATIVE_INFINITY) >= version) this.published.delete(key);
      else chunks[key] = version;
    }
    return { ...doc, chunks };
  }

  /**
   * First view once both world and size are known: the zoom a deep link asked for, else one where
   * pictures can be told apart.
   */
  private applyInitialScale(): void {
    if (this.initialScaleApplied || !this.world || !(this.cssSize.width > 0)) return;
    this.initialScaleApplied = true;
    const cam = this.camera.camera;
    const scale = this.requestedZoomDp ?? firstViewScale(this.cssSize.width);
    this.requestedZoomDp = null;
    this.camera.jumpTo({ x: cam.x, y: cam.y, scale });
  }

  private handleTap(x: number, y: number): void {
    const now = performance.now();
    if (this.opts.onTap?.()) {
      this.tapUsedAt = now;
      return;
    }
    const bounds = this.world?.bounds;
    // The second half of a double tap does nothing more than the first did.
    if (!bounds || now - this.tapUsedAt < TAP_ZOOM_REPEAT_MS) return;
    const camera = this.camera.camera;
    const sinceZoom = now - this.tapZoomedAt;
    if (!tapOpens(camera.scale, sinceZoom)) {
      // Too small to tell what is there: go closer, with the same spot under the finger.
      if (sinceZoom >= TAP_ZOOM_REPEAT_MS) this.tapZoomedAt = now;
      this.select(null, true);
      if (camera.scale < TAP_ZOOM_DP) {
        this.camera.animateZoom(TAP_ZOOM_DP / camera.scale, x, y, now);
        this.requestFrame();
        this.scheduleWanted();
      }
      return;
    }
    const hit = hitTest(bounds, camera, this.cssSize, x, y);
    const tile = { x: hit.x, y: hit.y };
    if (this.selected?.x === tile.x && this.selected.y === tile.y) {
      this.select(null, true);
    } else {
      this.select(tile, true);
    }
  }

  private visible(): { draws: ChunkDraw[]; camera: Camera } | null {
    const world = this.world;
    if (!world || !(this.cssSize.width > 0) || !(this.cssSize.height > 0)) return null;
    const camera = this.camera.camera;
    const tiles = visibleTiles(camera, this.cssSize).tiles;
    return { draws: visibleChunks(world.bounds, tiles, this.chunks.chunkSize), camera };
  }

  private frame(now: number): void {
    this.camera.tick(now);
    const vis = this.visible();
    const world = this.world;
    if (!vis || !world) {
      this.renderer.draw({
        tilePx: 0,
        dpr: this.dpr,
        camFracX: 0,
        camFracY: 0,
        colour: [],
        dim: 1,
      });
      return;
    }
    const { camera, draws } = vis;
    const tilePx = camera.scale * this.dpr;
    const lod = this.lod.update(tilePx);
    const size = this.chunks.chunkSize;
    const colour: ColourDraw[] = [];
    let imagesDrawn = 0;
    this.renderer.beginImages();
    for (const d of draws) {
      const entry = this.chunks.get(chunkKey(d.cx, d.cy));
      if (!entry) continue;
      colour.push({
        entry,
        originX: d.cx * size + d.offset_x - camera.x,
        originY: d.cy * size + d.offset_y - camera.y,
      });
      if (lod === 0) continue;
      for (const tile of entry.byLocal.values()) {
        if (
          tile.x < d.tiles.x0 ||
          tile.x > d.tiles.x1 ||
          tile.y < d.tiles.y0 ||
          tile.y > d.tiles.y1
        ) {
          continue;
        }
        const relX = tile.x + d.offset_x - camera.x;
        const relY = tile.y + d.offset_y - camera.y;
        if (this.opts.isHidden?.(tile.listing)) continue;
        if (this.drawBestImage(tile.image, lod, relX, relY)) imagesDrawn += 1;
      }
    }
    this.drawStandIn(world.bounds, camera, lod);
    const spot = this.spotFrame(world.bounds, camera, lod, now);
    const lift = this.liftFrame(world.bounds, camera, lod, now);
    const morePending = this.renderer.draw({
      tilePx,
      dpr: this.dpr,
      camFracX: camera.x - Math.floor(camera.x),
      camFracY: camera.y - Math.floor(camera.y),
      colour,
      dim: this.dimNow,
      lift: lift.input,
      spot: spot.input,
    });
    this.lastStats = { lod, chunksDrawn: colour.length, imagesDrawn };

    // Chunks are cheap to ask for every frame; images are planned on a throttle.
    this.chunks.request(this.wantedChunkKeys(draws, camera));
    this.scheduleWanted();
    this.reportCentre(world.bounds, camera);
    if (this.camera.moving || morePending || lift.animating || spot.animating) this.requestFrame();
  }

  /**
   * Advances the lift animation and describes the lifted tile: the tile under the hover point rises
   * (`LIFT_MS`), and settles back when the pointer leaves it. Tiles too small to
   * open on a tap (`tapOpens`) never lift.
   */
  private liftFrame(
    bounds: Bounds,
    camera: Camera,
    lod: number,
    now: number,
  ): { input: LiftInput | null; animating: boolean } {
    const dt = this.liftTime === null ? 0 : now - this.liftTime;
    this.liftTime = now;
    const point = tapOpens(camera.scale) ? this.hoverPoint : null;
    const { cursor } = this;
    const hit = cursor ?? (point ? hitTest(bounds, camera, this.cssSize, point.x, point.y) : null);
    const lit = this.spot?.light.tile;
    const under = hit && !(lit?.x === hit.x && lit.y === hit.y) ? { x: hit.x, y: hit.y } : null;
    const sameTile =
      under !== null &&
      this.liftTile !== null &&
      under.x === this.liftTile.x &&
      under.y === this.liftTile.y;
    if (under && !sameTile) {
      if (this.liftAmount > 0 && this.liftTile) {
        // Settle the old tile first; the new one rises once it is down.
        this.liftAmount = Math.max(0, this.liftAmount - dt / LIFT_MS);
      } else {
        this.liftTile = under;
        this.liftAmount = 0;
      }
    } else {
      const target = under ? 1 : 0;
      const step = dt / LIFT_MS;
      this.liftAmount =
        target > this.liftAmount
          ? Math.min(target, this.liftAmount + step)
          : Math.max(target, this.liftAmount - step);
    }
    if (this.liftAmount <= 0 && !under) this.liftTile = null;
    const tile = this.liftTile;
    const target = tile && under && sameTile ? 1 : 0;
    const animating = tile !== null && this.liftAmount !== target;
    if (!tile || this.liftAmount <= 0)
      return { input: null, animating: under !== null && !sameTile };
    const rel = this.nearestRel(bounds, camera, tile);
    const t = this.liftAmount;
    const eased = 1 - (1 - t) * (1 - t) * (1 - t);
    const input: LiftInput = {
      ...rel,
      ...this.looks(tile, lod),
      scale: 1 + (HOVER_SCALE - 1) * eased,
      shadow: eased,
      ring: cursor ? eased : 0,
    };
    // Under dimmed lights a tile lifts as dark as it lies there, but the keyboard's is always seen.
    return { input: this.dimNow < 1 && !cursor ? null : input, animating };
  }

  /** The colour and pictures of what is on `tile` (canonical). */
  private looks(tile: Tile, lod: number): Pick<LiftInput, 'colour' | 'images'> {
    const chunkTile = this.chunks.tileAt(tile.x, tile.y);
    let colour: [number, number, number] | null = null;
    if (this.chunks.isTaken(tile.x, tile.y)) colour = hexToRgbFloat(TAKEN_TILE_COLOUR);
    if (chunkTile) {
      try {
        colour = hexToRgbFloat(chunkTile.accent);
      } catch {
        colour = null;
      }
    }
    const shows = chunkTile && lod > 0 && !this.opts.isHidden?.(chunkTile.listing);
    return { colour, images: shows ? imageLevels(chunkTile.image, lod) : [] };
  }

  /** The light on the selected tile, unless the shell has put one elsewhere. */
  private lightNow(): Spotlight | null {
    if (this.spotlight) return this.spotlight;
    const tile = this.selected;
    if (!tile) return null;
    return { tile, dim: DIM_TILE, raised: true, offered: this.isFree(tile) === true };
  }

  /** Advances the lights (dimming, ring, glow) and describes the tile in the spotlight. */
  private spotFrame(
    bounds: Bounds,
    camera: Camera,
    lod: number,
    now: number,
  ): { input: LiftInput | null; animating: boolean } {
    const dt = this.spotTime === null ? 0 : now - this.spotTime;
    const light = this.lightNow();
    const target = light?.dim ?? 1;
    const step = (1 - DIM_DECISION) * (dt / (target > this.dimNow ? BRIGHTEN_MS : DIM_MS));
    this.dimNow =
      target > this.dimNow
        ? Math.min(target, this.dimNow + step)
        : Math.max(target, this.dimNow - step);
    if (light) {
      const same =
        this.spot?.light.tile.x === light.tile.x && this.spot.light.tile.y === light.tile.y;
      this.spot = { light, amount: same ? (this.spot?.amount ?? 0) : 0 };
    }
    const spot = this.spot;
    const to = light ? 1 : 0;
    if (spot) {
      spot.amount =
        to > spot.amount
          ? Math.min(to, spot.amount + dt / SPOT_MS)
          : Math.max(to, spot.amount - dt / SPOT_MS);
      if (!light && spot.amount <= 0) this.spot = null;
    }
    let burst = 0;
    if (this.glowFrom !== null) {
      burst = 1 - (now - this.glowFrom) / CELEBRATE_MS;
      if (burst <= 0) {
        burst = 0;
        this.glowFrom = null;
      }
    }
    const animating =
      this.dimNow !== target || (spot !== null && spot.amount !== to) || this.glowFrom !== null;
    this.spotTime = animating ? now : null;
    // The clock starts with the first frame of a change, so ask for the next one.
    if (!spot || !this.spot) return { input: null, animating };
    const { light: l, amount } = spot;
    const eased = 1 - (1 - amount) * (1 - amount);
    const draft = l.draft && this.draftKey ? imageLevels(this.draftKey, MAX_IMAGE_LEVEL) : null;
    if (draft) this.keepDraft();
    const looks = this.looks(l.tile, lod);
    return {
      input: {
        ...this.nearestRel(bounds, camera, canonical(bounds, l.tile.x, l.tile.y)),
        colour: l.offered || draft ? null : looks.colour,
        images: draft ?? (l.offered ? [] : looks.images),
        scale: 1 + (l.raised ? SPOT_SCALE - 1 : 0) * eased,
        shadow: l.raised ? eased : 0,
        ring: eased,
        glow: l.quiet ? 0 : eased * (1 + burst * CELEBRATE_GLOW),
        plus: l.offered ? eased : 0,
      },
      animating,
    };
  }

  /** Top-left of the copy of `tile` nearest the camera, relative to the camera. */
  private nearestRel(bounds: Bounds, camera: Camera, tile: Tile): { x: number; y: number } {
    const w = worldWidth(bounds);
    const h = worldHeight(bounds);
    const kx = Math.round((camera.x - (tile.x + 0.5)) / w);
    const ky = Math.round((camera.y - (tile.y + 0.5)) / h);
    return { x: tile.x + kx * w - camera.x, y: tile.y + ky * h - camera.y };
  }

  /** Draws the target level if cached, else the nearest lower one, else a higher one. */
  private drawBestImage(imageId: string, lod: number, relX: number, relY: number): boolean {
    for (let level = lod; level >= 1; level--) {
      if (this.renderer.addImage(level, imageKey(imageId, level), relX, relY)) return true;
    }
    for (let level = lod + 1; level <= MAX_IMAGE_LEVEL; level++) {
      if (this.renderer.addImage(level, imageKey(imageId, level), relX, relY)) return true;
    }
    return false;
  }

  private reportCentre(bounds: Bounds, camera: Camera): void {
    const c = canonical(bounds, Math.floor(camera.x), Math.floor(camera.y));
    const zoomDp = Math.round(camera.scale);
    if (this.lastCentre?.x === c.x && this.lastCentre.y === c.y && this.lastZoomDp === zoomDp)
      return;
    this.lastCentre = c;
    this.lastZoomDp = zoomDp;
    this.opts.onViewChange?.(c, zoomDp);
  }

  private wantedChunkKeys(draws: readonly ChunkDraw[], camera: Camera): string[] {
    const size = this.chunks.chunkSize;
    return draws
      .map((d) => {
        const cxMid = d.cx * size + d.offset_x + size / 2 - camera.x;
        const cyMid = d.cy * size + d.offset_y + size / 2 - camera.y;
        return { key: chunkKey(d.cx, d.cy), dist: cxMid * cxMid + cyMid * cyMid };
      })
      .sort((a, b) => a.dist - b.dist)
      .map((d) => d.key);
  }

  private scheduleWanted(): void {
    if (this.wantedTimer !== null || this.disposed) return;
    this.wantedTimer = setTimeout(() => {
      this.wantedTimer = null;
      this.updateWanted();
    }, WANTED_THROTTLE_MS);
  }

  /** Plans image requests: nearest the centre first, degrading levels past atlas capacity. */
  private updateWanted(): void {
    const vis = this.visible();
    const lod = this.lod.level;
    if (!vis || lod === null) return;
    const { camera, draws } = vis;
    this.chunks.request(this.wantedChunkKeys(draws, camera));
    if (lod === 0) {
      this.images.setWanted([]);
      return;
    }
    const candidates: { image: string; dist: number }[] = [];
    for (const d of draws) {
      const entry = this.chunks.get(chunkKey(d.cx, d.cy));
      if (!entry) continue;
      for (const tile of entry.byLocal.values()) {
        if (
          tile.x < d.tiles.x0 ||
          tile.x > d.tiles.x1 ||
          tile.y < d.tiles.y0 ||
          tile.y > d.tiles.y1
        ) {
          continue;
        }
        if (this.opts.isHidden?.(tile.listing)) continue;
        const dx = tile.x + d.offset_x + 0.5 - camera.x;
        const dy = tile.y + d.offset_y + 0.5 - camera.y;
        candidates.push({ image: tile.image, dist: dx * dx + dy * dy });
      }
    }
    candidates.sort((a, b) => a.dist - b.dist);
    const levels = planImageLevels(candidates.length, lod, this.renderer.capacities);
    const cdn = this.opts.config.cdn_base_url;
    const sizes = this.opts.config.limits.images.variant_sizes_px;
    const requests: ImageRequest[] = [];
    candidates.forEach((c, i) => {
      const level = levels[i] ?? 0;
      if (level === 0) return;
      const key = imageKey(c.image, level);
      if (this.renderer.hasImage(level, key)) return;
      requests.push({
        key,
        url: `${cdn}/${imageObjectKey(c.image, level, sizes)}`,
        px: variantPx(sizes, level),
      });
    });
    this.images.setWanted(requests);
  }
}

/** How close to the edges the keyboard's tile stands, and to the top, where the bar is (dp). */
const CURSOR_EDGE_DP = 24;
const CURSOR_TOP_DP = 96;
/** Duration of the lift (and of settling back), in ms. */
const LIFT_MS = 120;
/** How much stronger the glow is when a picture has just gone up. */
const CELEBRATE_GLOW = 1.2;

/** The variants of a picture to try: `lod`, then smaller ones, then larger ones. */
function imageLevels(image: string, lod: number): { level: number; key: string }[] {
  const out: { level: number; key: string }[] = [];
  for (let level = lod; level >= 1; level--) out.push({ level, key: imageKey(image, level) });
  for (let level = lod + 1; level <= MAX_IMAGE_LEVEL; level++)
    out.push({ level, key: imageKey(image, level) });
  return out;
}

function imageKey(imageId: string, level: number): string {
  return `${imageId}/${level}`;
}

function levelOfKey(key: string): number {
  return Number(key.slice(key.lastIndexOf('/') + 1));
}
