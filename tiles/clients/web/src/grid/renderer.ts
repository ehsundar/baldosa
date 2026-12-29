/**
 * Hand-written WebGL2 wall renderer (tiles/docs/grid-and-rendering.md §6.2, ADR-0007). Owns every GPU
 * resource: programs, the unit quad, per-chunk colour instance buffers, per-LOD texture-array
 * atlases and the per-frame image instance buffers. It draws exactly what the wall hands it; the
 * wall decides what is visible and when a frame is needed (render only when dirty).
 */
import { SlotAllocator, atlasLayout, ATLAS_LAYER_PX, type AtlasLayout } from './atlas';
import { variantPx } from './docs';
import type { ChunkEntry } from './chunks';
import { getUniform, getWebGl2Context, hexToRgbFloat, linkProgram } from './gl';
import {
  IMAGE_INSTANCE_OFFSET_POS,
  IMAGE_INSTANCE_OFFSET_SLOT,
  IMAGE_INSTANCE_STRIDE_BYTES,
  INSTANCE_OFFSET_COLOUR,
  INSTANCE_OFFSET_TILE,
  INSTANCE_STRIDE_BYTES,
  ImageInstances,
  buildChunkInstances,
} from './instances';
import {
  ATTR_COLOUR,
  ATTR_CORNER,
  ATTR_POS,
  ATTR_SLOT,
  ATTR_TILE,
  colourFragmentShader,
  colourVertexShader,
  fullscreenVertexShader,
  imageFragmentShader,
  imageVertexShader,
  liftFragmentShader,
  liftVertexShader,
  linesFragmentShader,
  selectionFragmentShader,
  selectionVertexShader,
} from './shaders';
import { gridLineAlpha, gridLineWidthPx } from './view';

export type CreateRendererResult =
  { ok: true; renderer: GridRenderer } | { ok: false; reason: string };

/*
 * Wall palette: Baldosa's (docs/baldosa-logo/README.md), as in the panels over it, so they read as one
 * surface. The wall itself is the UI's `--wall`.
 */
/** Empty tiles (the clear colour): "empty tile", half way to night, so that the pictures stand out. */
export const EMPTY_TILE_COLOUR = '#151f1a';
/** Taken tiles without a picture: plainly a tile, but quieter than any picture. */
export const TAKEN_TILE_COLOUR = '#3a4a42';
/** Grid lines, drawn over tiles once they are large enough (§6): night, the wall. */
export const GRID_LINE_COLOUR = '#0b1310';
/** Selected-tile outline: bright gold, #E3C47E. */
export const SELECTION_COLOUR: readonly [number, number, number, number] = [0.89, 0.769, 0.494, 1];
/** Selected-tile outline width in CSS px. */
export const SELECTION_BORDER_CSS_PX = 2;
/** Tile corner radius as a fraction of the tile size, capped at `TILE_CORNER_MAX_CSS_PX`. */
export const TILE_CORNER_FRACTION = 0.1;
export const TILE_CORNER_MAX_CSS_PX = 10;
/** The lifted tile: extra scale, rise and shadow (fractions of the tile size) at full lift. */
export const LIFT_SCALE = 0.08;
export const LIFT_RISE = 0.04;
export const LIFT_SHADOW_DY = 0.07;
export const LIFT_SHADOW_BLUR = 0.16;
export const LIFT_SHADOW_ALPHA = 0.55;
/** An empty tile lifts as a slightly lighter square (glow), inviting a purchase. */
export const LIFT_EMPTY_COLOUR = '#3a3a29';

/** Corner radius in physical pixels for tiles `tilePx` wide (tiny tiles stay square). */
export function tileCornerPx(tilePx: number, dpr: number): number {
  return Math.min(tilePx * TILE_CORNER_FRACTION, TILE_CORNER_MAX_CSS_PX * dpr);
}

/** Decoded images uploaded to atlases per frame at most, to avoid jank (§6.2). */
export const MAX_UPLOADS_PER_FRAME = 4;
/** Highest LOD level with an atlas (L1..L3). */
export const MAX_IMAGE_LEVEL = 3;

const UNIT_QUAD = new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]);
const syncPixel = new Uint8Array(4);

/** One chunk to draw: `originX/Y` is the chunk's first tile (plus copy offset) minus the camera. */
export interface ColourDraw {
  readonly entry: ChunkEntry;
  readonly originX: number;
  readonly originY: number;
}

export interface FrameInput {
  /** On-screen tile size in physical pixels (`s × dpr`). */
  readonly tilePx: number;
  readonly dpr: number;
  /** Fractional part of the camera, for the grid-line pass. */
  readonly camFracX: number;
  readonly camFracY: number;
  readonly colour: readonly ColourDraw[];
  /** Selected tile's top-left relative to the camera, if visible. */
  readonly selection: { x: number; y: number } | null;
  /** The lifted tile (hover or a resting finger), if any. */
  readonly lift?: LiftInput | null;
}

export interface LiftInput {
  /** Top-left relative to the camera. */
  readonly x: number;
  readonly y: number;
  /** 0 (flat) … 1 (fully lifted), already eased. */
  readonly amount: number;
  /** Tile colour (0..1 rgb), or `null` for an empty tile. */
  readonly colour: readonly [number, number, number] | null;
  /** Image variants to try, best first: the first one in an atlas is drawn. */
  readonly images: readonly { readonly level: number; readonly key: string }[];
}

interface Programs {
  colour: WebGLProgram;
  image: WebGLProgram;
  lines: WebGLProgram;
  selection: WebGLProgram;
  lift: WebGLProgram;
  quad: WebGLBuffer;
  linesVao: WebGLVertexArrayObject;
  selectionVao: WebGLVertexArrayObject;
  imageVao: WebGLVertexArrayObject;
  imageBuffer: WebGLBuffer;
  u: Record<string, WebGLUniformLocation>;
}

interface ChunkGpu {
  version: number;
  vao: WebGLVertexArrayObject;
  buffer: WebGLBuffer;
  count: number;
}

interface Atlas {
  layout: AtlasLayout;
  slots: SlotAllocator;
  texture: WebGLTexture | null;
  instances: ImageInstances;
}

interface PendingUpload {
  key: string;
  level: number;
  image: TexImageSource & { close?: () => void };
}

export class GridRenderer {
  private readonly canvas: HTMLCanvasElement;
  private readonly gl: WebGL2RenderingContext;
  private programs: Programs | null = null;
  private readonly chunks = new Map<string, ChunkGpu>();
  private atlases: (Atlas | null)[] = [];
  private pending: PendingUpload[] = [];
  private contextLost = false;
  private readonly clear = hexToRgbFloat(EMPTY_TILE_COLOUR);
  private readonly lineColour = hexToRgbFloat(GRID_LINE_COLOUR);
  private readonly emptyLiftColour = hexToRgbFloat(LIFT_EMPTY_COLOUR);
  private readonly chunkSize: number;

  /** Called after a context restore: everything derived (chunks, images) must be re-supplied. */
  onRestored: (() => void) | null = null;

  /**
   * `variantSizesPx` is `limits.images.variant_sizes_px` from `/v1/config`: the slot size of each
   * image level's atlas (levels beyond `MAX_IMAGE_LEVEL` are not drawn).
   */
  static create(
    canvas: HTMLCanvasElement,
    chunkSize: number,
    variantSizesPx: readonly number[],
  ): CreateRendererResult {
    if (typeof WebGL2RenderingContext === 'undefined') {
      return { ok: false, reason: 'This browser does not support WebGL2.' };
    }
    const gl = getWebGl2Context(canvas);
    if (!gl) {
      return {
        ok: false,
        reason: 'WebGL2 is unavailable (it may be disabled, or the GPU is blocklisted).',
      };
    }
    try {
      return { ok: true, renderer: new GridRenderer(canvas, gl, chunkSize, variantSizesPx) };
    } catch (err) {
      return { ok: false, reason: err instanceof Error ? err.message : String(err) };
    }
  }

  private constructor(
    canvas: HTMLCanvasElement,
    gl: WebGL2RenderingContext,
    chunkSize: number,
    private readonly variantSizesPx: readonly number[],
  ) {
    this.canvas = canvas;
    this.gl = gl;
    this.chunkSize = chunkSize;
    this.programs = this.createPrograms();
    this.atlases = this.createAtlases();
    canvas.addEventListener('webglcontextlost', this.handleContextLost);
    canvas.addEventListener('webglcontextrestored', this.handleContextRestored);
  }

  get bufferWidth(): number {
    return this.gl.drawingBufferWidth;
  }

  get bufferHeight(): number {
    return this.gl.drawingBufferHeight;
  }

  get lost(): boolean {
    return this.contextLost;
  }

  /** Slot capacity per LOD level (index 0 = colour only, capacity 0). */
  get capacities(): number[] {
    return this.atlases.map((a) => a?.layout.capacity ?? 0);
  }

  get pendingUploads(): number {
    return this.pending.length;
  }

  /** Sizes the drawing buffer in physical pixels. */
  resize(widthPx: number, heightPx: number): void {
    if (this.canvas.width !== widthPx) this.canvas.width = widthPx;
    if (this.canvas.height !== heightPx) this.canvas.height = heightPx;
  }

  /** Whether an image (`key` = `{image}/{level}`) is in its atlas or waiting to be uploaded. */
  hasImage(level: number, key: string): boolean {
    return (
      (this.atlases[level]?.slots.has(key) ?? false) ||
      this.pending.some((p) => p.key === key && p.level === level)
    );
  }

  /** Queues a decoded image for upload (at most `MAX_UPLOADS_PER_FRAME` per frame). */
  queueUpload(level: number, key: string, image: PendingUpload['image']): void {
    if (this.contextLost || !this.atlases[level]) {
      image.close?.();
      return;
    }
    this.pending.push({ key, level, image });
  }

  /** Releases the colour buffer of an evicted chunk. */
  releaseChunk(key: string): void {
    const gpu = this.chunks.get(key);
    if (!gpu) return;
    this.gl.deleteBuffer(gpu.buffer);
    this.gl.deleteVertexArray(gpu.vao);
    this.chunks.delete(key);
  }

  /** Starts a frame's image list. */
  beginImages(): void {
    for (const atlas of this.atlases) atlas?.instances.reset();
  }

  /**
   * Adds the image for a tile if its `level` variant is in the atlas; returns false otherwise.
   * Marks the slot as drawn (LRU).
   */
  addImage(level: number, key: string, relX: number, relY: number): boolean {
    const atlas = this.atlases[level];
    if (!atlas) return false;
    const slot = atlas.slots.use(key);
    if (slot === undefined) return false;
    const layer = Math.floor(slot / atlas.layout.slotsPerLayer);
    atlas.instances.push(relX, relY, layer, slot % atlas.layout.slotsPerLayer);
    return true;
  }

  /** Draws one frame. Returns true if uploads remain (the caller should schedule another frame). */
  draw(frame: FrameInput): boolean {
    const p = this.programs;
    if (!p || this.contextLost) return false;
    const gl = this.gl;
    this.flushUploads();
    const width = gl.drawingBufferWidth;
    const height = gl.drawingBufferHeight;

    gl.viewport(0, 0, width, height);
    gl.clearColor(this.clear[0], this.clear[1], this.clear[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT);
    if (!(frame.tilePx > 0)) return this.pending.length > 0;

    // Colour layer: one instanced draw per visible chunk. Blended (premultiplied alpha) for the
    // anti-aliased rounded corners.
    const radiusPx = tileCornerPx(frame.tilePx, frame.dpr);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.useProgram(p.colour);
    gl.uniform1f(p.u.colourTilePx ?? null, frame.tilePx);
    gl.uniform1f(p.u.colourRadius ?? null, radiusPx);
    gl.uniform2f(p.u.colourViewport ?? null, width, height);
    for (const d of frame.colour) {
      const gpu = this.chunkGpu(d.entry);
      if (!gpu || gpu.count === 0) continue;
      gl.uniform2f(p.u.colourOrigin ?? null, d.originX, d.originY);
      gl.bindVertexArray(gpu.vao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, gpu.count);
    }

    // Image layer: one draw per atlas with anything to show.
    gl.useProgram(p.image);
    gl.uniform1f(p.u.imageTilePx ?? null, frame.tilePx);
    gl.uniform1f(p.u.imageRadius ?? null, radiusPx);
    gl.uniform2f(p.u.imageViewport ?? null, width, height);
    gl.uniform1i(p.u.imageAtlas ?? null, 0);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindVertexArray(p.imageVao);
    for (const atlas of this.atlases) {
      if (!atlas?.texture || atlas.instances.count === 0) continue;
      const { layout } = atlas;
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, atlas.texture);
      gl.uniform1ui(p.u.imageSlotsPerRow ?? null, layout.slotsPerRow);
      gl.uniform1f(p.u.imageSlotUv ?? null, layout.slotPx / ATLAS_LAYER_PX);
      gl.uniform1f(p.u.imageInset ?? null, 0.5 / layout.slotPx);
      gl.bindBuffer(gl.ARRAY_BUFFER, p.imageBuffer);
      gl.bufferData(gl.ARRAY_BUFFER, atlas.instances.view(), gl.STREAM_DRAW);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, atlas.instances.count);
    }

    // Grid lines, the lifted tile and the selection, blended (premultiplied alpha).
    const lineAlpha = gridLineAlpha(frame.tilePx);
    if (lineAlpha > 0) {
      gl.useProgram(p.lines);
      gl.uniform2f(p.u.linesCamFrac ?? null, frame.camFracX, frame.camFracY);
      gl.uniform1f(p.u.linesTilePx ?? null, frame.tilePx);
      gl.uniform2f(p.u.linesViewport ?? null, width, height);
      gl.uniform1f(p.u.linesLinePx ?? null, gridLineWidthPx(frame.dpr));
      gl.uniform1f(p.u.linesAlpha ?? null, lineAlpha);
      gl.uniform3f(p.u.linesColour ?? null, ...this.lineColour);
      gl.bindVertexArray(p.linesVao);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    if (frame.lift && frame.lift.amount > 0) this.drawLift(frame, frame.lift, radiusPx);
    if (frame.selection) {
      gl.useProgram(p.selection);
      gl.uniform2f(p.u.selPos ?? null, frame.selection.x, frame.selection.y);
      gl.uniform1f(p.u.selTilePx ?? null, frame.tilePx);
      gl.uniform2f(p.u.selViewport ?? null, width, height);
      gl.uniform1f(p.u.selBorderPx ?? null, Math.max(1, SELECTION_BORDER_CSS_PX * frame.dpr));
      gl.uniform4f(p.u.selColour ?? null, ...SELECTION_COLOUR);
      gl.bindVertexArray(p.selectionVao);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    }
    gl.bindVertexArray(null);
    return this.pending.length > 0;
  }

  /** The lifted tile: scaled, raised, over a soft shadow (one quad). */
  private drawLift(frame: FrameInput, lift: LiftInput, radiusPx: number): void {
    const p = this.programs;
    if (!p) return;
    const gl = this.gl;
    const t = lift.amount;
    const tilePx = frame.tilePx;
    let image: { atlas: Atlas; slot: number } | null = null;
    for (const candidate of lift.images) {
      const atlas = this.atlases[candidate.level];
      const slot = atlas?.texture ? atlas.slots.use(candidate.key) : undefined;
      if (atlas && slot !== undefined) {
        image = { atlas, slot };
        break;
      }
    }
    gl.useProgram(p.lift);
    gl.uniform2f(p.u.liftPos ?? null, lift.x, lift.y);
    gl.uniform1f(p.u.liftTilePx ?? null, tilePx);
    gl.uniform2f(p.u.liftViewport ?? null, gl.drawingBufferWidth, gl.drawingBufferHeight);
    gl.uniform1f(
      p.u.liftExtent ?? null,
      0.5 * (1 + LIFT_SCALE) + LIFT_RISE + LIFT_SHADOW_DY + LIFT_SHADOW_BLUR,
    );
    gl.uniform1f(p.u.liftRadius ?? null, radiusPx);
    gl.uniform1f(p.u.liftScale ?? null, 1 + LIFT_SCALE * t);
    gl.uniform1f(p.u.liftRise ?? null, LIFT_RISE * t * tilePx);
    gl.uniform1f(p.u.liftShadowDy ?? null, LIFT_SHADOW_DY * t * tilePx);
    gl.uniform1f(p.u.liftShadowBlur ?? null, Math.max(1, LIFT_SHADOW_BLUR * tilePx));
    gl.uniform1f(p.u.liftShadowAlpha ?? null, LIFT_SHADOW_ALPHA * t);
    gl.uniform1f(p.u.liftSheen ?? null, t);
    gl.uniform3f(p.u.liftColour ?? null, ...(lift.colour ?? this.emptyLiftColour));
    gl.uniform1i(p.u.liftAtlas ?? null, 0);
    gl.activeTexture(gl.TEXTURE0);
    if (image) {
      const { layout } = image.atlas;
      gl.bindTexture(gl.TEXTURE_2D_ARRAY, image.atlas.texture);
      gl.uniform1i(p.u.liftHasImage ?? null, 1);
      gl.uniform1f(p.u.liftLayer ?? null, Math.floor(image.slot / layout.slotsPerLayer));
      const inLayer = image.slot % layout.slotsPerLayer;
      gl.uniform2f(
        p.u.liftCell ?? null,
        inLayer % layout.slotsPerRow,
        Math.floor(inLayer / layout.slotsPerRow),
      );
      gl.uniform1f(p.u.liftSlotUv ?? null, layout.slotPx / ATLAS_LAYER_PX);
      gl.uniform1f(p.u.liftInset ?? null, 0.5 / layout.slotPx);
    } else {
      gl.uniform1i(p.u.liftHasImage ?? null, 0);
    }
    gl.bindVertexArray(p.selectionVao);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  }

  /** Blocks until the GPU has finished the last frame (benchmarks only). */
  syncGpu(): void {
    this.gl.readPixels(0, 0, 1, 1, this.gl.RGBA, this.gl.UNSIGNED_BYTE, syncPixel);
  }

  dispose(): void {
    this.canvas.removeEventListener('webglcontextlost', this.handleContextLost);
    this.canvas.removeEventListener('webglcontextrestored', this.handleContextRestored);
    for (const p of this.pending) p.image.close?.();
    this.pending = [];
    this.deleteAll();
  }

  private flushUploads(): void {
    const gl = this.gl;
    let n = 0;
    while (n < MAX_UPLOADS_PER_FRAME && this.pending.length > 0) {
      const up = this.pending.shift();
      if (!up) break;
      const atlas = this.atlases[up.level];
      if (atlas) {
        atlas.texture ??= this.createAtlasTexture(atlas.layout);
        const { slot } = atlas.slots.acquire(up.key);
        const { layout } = atlas;
        const layer = Math.floor(slot / layout.slotsPerLayer);
        const inLayer = slot % layout.slotsPerLayer;
        const col = inLayer % layout.slotsPerRow;
        const row = Math.floor(inLayer / layout.slotsPerRow);
        gl.bindTexture(gl.TEXTURE_2D_ARRAY, atlas.texture);
        gl.texSubImage3D(
          gl.TEXTURE_2D_ARRAY,
          0,
          col * layout.slotPx,
          row * layout.slotPx,
          layer,
          layout.slotPx,
          layout.slotPx,
          1,
          gl.RGBA,
          gl.UNSIGNED_BYTE,
          up.image,
        );
        n += 1;
      }
      up.image.close?.();
    }
  }

  private createAtlasTexture(layout: AtlasLayout): WebGLTexture {
    const gl = this.gl;
    const tex = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D_ARRAY, tex);
    gl.texStorage3D(
      gl.TEXTURE_2D_ARRAY,
      1,
      gl.RGBA8,
      ATLAS_LAYER_PX,
      ATLAS_LAYER_PX,
      layout.layers,
    );
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D_ARRAY, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return tex;
  }

  private chunkGpu(entry: ChunkEntry): ChunkGpu | null {
    const existing = this.chunks.get(entry.key);
    if (existing?.version === entry.doc.version) return existing;
    if (existing) this.releaseChunk(entry.key);
    const p = this.programs;
    if (!p) return null;
    const gl = this.gl;
    const { data, count } = buildChunkInstances(
      entry.byLocal,
      entry.taken,
      TAKEN_TILE_COLOUR,
      this.chunkSize,
    );
    const vao = gl.createVertexArray();
    const buffer = gl.createBuffer();
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, p.quad);
    gl.enableVertexAttribArray(ATTR_CORNER);
    gl.vertexAttribPointer(ATTR_CORNER, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(ATTR_TILE);
    gl.vertexAttribIPointer(ATTR_TILE, 2, gl.SHORT, INSTANCE_STRIDE_BYTES, INSTANCE_OFFSET_TILE);
    gl.vertexAttribDivisor(ATTR_TILE, 1);
    gl.enableVertexAttribArray(ATTR_COLOUR);
    gl.vertexAttribPointer(
      ATTR_COLOUR,
      4,
      gl.UNSIGNED_BYTE,
      true,
      INSTANCE_STRIDE_BYTES,
      INSTANCE_OFFSET_COLOUR,
    );
    gl.vertexAttribDivisor(ATTR_COLOUR, 1);
    gl.bindVertexArray(null);
    const gpu = { version: entry.doc.version, vao, buffer, count };
    this.chunks.set(entry.key, gpu);
    return gpu;
  }

  private createPrograms(): Programs {
    const gl = this.gl;
    const colour = linkProgram(gl, colourVertexShader, colourFragmentShader);
    const image = linkProgram(gl, imageVertexShader, imageFragmentShader);
    const lines = linkProgram(gl, fullscreenVertexShader, linesFragmentShader);
    const selection = linkProgram(gl, selectionVertexShader, selectionFragmentShader);
    const lift = linkProgram(gl, liftVertexShader, liftFragmentShader);

    const quad = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, quad);
    gl.bufferData(gl.ARRAY_BUFFER, UNIT_QUAD, gl.STATIC_DRAW);

    const linesVao = gl.createVertexArray();

    const selectionVao = gl.createVertexArray();
    gl.bindVertexArray(selectionVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, quad);
    gl.enableVertexAttribArray(ATTR_CORNER);
    gl.vertexAttribPointer(ATTR_CORNER, 2, gl.FLOAT, false, 0, 0);

    const imageVao = gl.createVertexArray();
    const imageBuffer = gl.createBuffer();
    gl.bindVertexArray(imageVao);
    gl.bindBuffer(gl.ARRAY_BUFFER, quad);
    gl.enableVertexAttribArray(ATTR_CORNER);
    gl.vertexAttribPointer(ATTR_CORNER, 2, gl.FLOAT, false, 0, 0);
    gl.bindBuffer(gl.ARRAY_BUFFER, imageBuffer);
    gl.enableVertexAttribArray(ATTR_POS);
    gl.vertexAttribPointer(
      ATTR_POS,
      2,
      gl.FLOAT,
      false,
      IMAGE_INSTANCE_STRIDE_BYTES,
      IMAGE_INSTANCE_OFFSET_POS,
    );
    gl.vertexAttribDivisor(ATTR_POS, 1);
    gl.enableVertexAttribArray(ATTR_SLOT);
    gl.vertexAttribIPointer(
      ATTR_SLOT,
      2,
      gl.UNSIGNED_SHORT,
      IMAGE_INSTANCE_STRIDE_BYTES,
      IMAGE_INSTANCE_OFFSET_SLOT,
    );
    gl.vertexAttribDivisor(ATTR_SLOT, 1);
    gl.bindVertexArray(null);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);

    const u = (program: WebGLProgram, name: string) => getUniform(gl, program, name);
    return {
      colour,
      image,
      lines,
      selection,
      lift,
      quad,
      linesVao,
      selectionVao,
      imageVao,
      imageBuffer,
      u: {
        colourOrigin: u(colour, 'u_origin'),
        colourTilePx: u(colour, 'u_tile_px'),
        colourViewport: u(colour, 'u_viewport'),
        colourRadius: u(colour, 'u_radius_px'),
        imageRadius: u(image, 'u_radius_px'),
        liftPos: u(lift, 'u_pos'),
        liftTilePx: u(lift, 'u_tile_px'),
        liftViewport: u(lift, 'u_viewport'),
        liftExtent: u(lift, 'u_extent'),
        liftRadius: u(lift, 'u_radius_px'),
        liftScale: u(lift, 'u_scale'),
        liftRise: u(lift, 'u_rise_px'),
        liftShadowDy: u(lift, 'u_shadow_dy_px'),
        liftShadowBlur: u(lift, 'u_shadow_blur_px'),
        liftShadowAlpha: u(lift, 'u_shadow_alpha'),
        liftSheen: u(lift, 'u_sheen'),
        liftColour: u(lift, 'u_colour'),
        liftAtlas: u(lift, 'u_atlas'),
        liftHasImage: u(lift, 'u_has_image'),
        liftLayer: u(lift, 'u_layer'),
        liftCell: u(lift, 'u_cell'),
        liftSlotUv: u(lift, 'u_slot_uv'),
        liftInset: u(lift, 'u_inset'),
        imageTilePx: u(image, 'u_tile_px'),
        imageViewport: u(image, 'u_viewport'),
        imageSlotsPerRow: u(image, 'u_slots_per_row'),
        imageSlotUv: u(image, 'u_slot_uv'),
        imageInset: u(image, 'u_inset'),
        imageAtlas: u(image, 'u_atlas'),
        linesCamFrac: u(lines, 'u_cam_frac'),
        linesTilePx: u(lines, 'u_tile_px'),
        linesViewport: u(lines, 'u_viewport'),
        linesLinePx: u(lines, 'u_line_px'),
        linesAlpha: u(lines, 'u_line_alpha'),
        linesColour: u(lines, 'u_line_colour'),
        selPos: u(selection, 'u_pos'),
        selTilePx: u(selection, 'u_tile_px'),
        selViewport: u(selection, 'u_viewport'),
        selBorderPx: u(selection, 'u_border_px'),
        selColour: u(selection, 'u_colour'),
      },
    };
  }

  private createAtlases(): (Atlas | null)[] {
    const gl = this.gl;
    const maxLayers = gl.getParameter(gl.MAX_ARRAY_TEXTURE_LAYERS) as number;
    const atlases: (Atlas | null)[] = [null];
    const levels = Math.min(MAX_IMAGE_LEVEL, this.variantSizesPx.length);
    for (let level = 1; level <= levels; level++) {
      const layout = atlasLayout(
        level,
        variantPx(this.variantSizesPx, level),
        ATLAS_LAYER_PX,
        maxLayers,
      );
      atlases.push({
        layout,
        slots: new SlotAllocator(layout.capacity),
        texture: null, // allocated on first upload, so unused levels cost nothing
        instances: new ImageInstances(),
      });
    }
    return atlases;
  }

  private deleteAll(): void {
    const gl = this.gl;
    for (const key of [...this.chunks.keys()]) this.releaseChunk(key);
    for (const atlas of this.atlases) {
      if (atlas?.texture) gl.deleteTexture(atlas.texture);
      if (atlas) {
        atlas.texture = null;
        atlas.slots.clear();
      }
    }
    const p = this.programs;
    if (!p) return;
    gl.deleteProgram(p.colour);
    gl.deleteProgram(p.image);
    gl.deleteProgram(p.lines);
    gl.deleteProgram(p.selection);
    gl.deleteProgram(p.lift);
    gl.deleteBuffer(p.quad);
    gl.deleteBuffer(p.imageBuffer);
    gl.deleteVertexArray(p.linesVao);
    gl.deleteVertexArray(p.selectionVao);
    gl.deleteVertexArray(p.imageVao);
    this.programs = null;
  }

  private readonly handleContextLost = (event: Event): void => {
    // Prevent the default so the browser may restore the context later.
    event.preventDefault();
    this.contextLost = true;
    // Every GL object is gone with the context; forget them without calling into GL.
    this.programs = null;
    this.chunks.clear();
    for (const atlas of this.atlases) {
      if (atlas) {
        atlas.texture = null;
        atlas.slots.clear();
      }
    }
    for (const p of this.pending) p.image.close?.();
    this.pending = [];
  };

  private readonly handleContextRestored = (): void => {
    this.contextLost = false;
    this.programs = this.createPrograms();
    this.onRestored?.();
  };
}
