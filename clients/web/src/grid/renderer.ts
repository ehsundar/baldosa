import { getUniform, getWebGl2Context, hexToRgbFloat, linkProgram } from './gl';
import { INSTANCE_OFFSET_COLOUR, INSTANCE_OFFSET_TILE, INSTANCE_STRIDE_BYTES } from './instances';
import {
  ATTR_COLOUR,
  ATTR_CORNER,
  ATTR_TILE,
  colourFragmentShader,
  colourVertexShader,
} from './shaders';
import { gridLineAlpha, gridLineWidthPx, summariseFrameTimes } from './view';

/** Camera in world units; `tileSize` is the on-screen tile size in CSS pixels. */
export interface Camera {
  x: number;
  y: number;
  tileSize: number;
}

export type CreateRendererResult =
  { ok: true; renderer: GridRenderer } | { ok: false; reason: string };

/** Background drawn wherever there is no tile (and between tiles once grid lines appear). */
export const BACKGROUND_COLOUR = '#0b0d12';

/** Unit quad as a triangle strip: (0,0) (1,0) (0,1) (1,1). */
const UNIT_QUAD = new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]);

/** Scratch target for the benchmark's GPU sync read. */
const syncPixel = new Uint8Array(4);

interface GpuResources {
  program: WebGLProgram;
  vao: WebGLVertexArrayObject;
  quadBuffer: WebGLBuffer;
  instanceBuffer: WebGLBuffer;
  uCamera: WebGLUniformLocation;
  uTilePx: WebGLUniformLocation;
  uViewport: WebGLUniformLocation;
  uLinePx: WebGLUniformLocation;
  uLineAlpha: WebGLUniformLocation;
  uLineColour: WebGLUniformLocation;
}

/**
 * Minimal instanced-quad renderer for the colour layer. Draws only when marked dirty: callers
 * change state and call `requestRender()`, which schedules at most one animation frame.
 */
export class GridRenderer {
  private readonly canvas: HTMLCanvasElement;
  private readonly gl: WebGL2RenderingContext;
  private resources: GpuResources | null = null;
  private instances: ArrayBuffer = new ArrayBuffer(0);
  private instanceCount = 0;
  private dpr = 1;
  private frameHandle: number | null = null;
  private contextLost = false;
  private readonly clear = hexToRgbFloat(BACKGROUND_COLOUR);

  readonly camera: Camera = { x: 0, y: 0, tileSize: 16 };

  /** Called after each rendered frame with its CPU time in milliseconds. */
  onFrame: ((cpuMs: number) => void) | null = null;

  static create(canvas: HTMLCanvasElement): CreateRendererResult {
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
      return { ok: true, renderer: new GridRenderer(canvas, gl) };
    } catch (err) {
      return { ok: false, reason: err instanceof Error ? err.message : String(err) };
    }
  }

  private constructor(canvas: HTMLCanvasElement, gl: WebGL2RenderingContext) {
    this.canvas = canvas;
    this.gl = gl;
    this.resources = this.createResources();
    canvas.addEventListener('webglcontextlost', this.handleContextLost);
    canvas.addEventListener('webglcontextrestored', this.handleContextRestored);
  }

  get bufferWidth(): number {
    return this.gl.drawingBufferWidth;
  }

  get bufferHeight(): number {
    return this.gl.drawingBufferHeight;
  }

  /** Replaces the instance data (layout in `instances.ts`). */
  setInstances(data: ArrayBuffer, count: number): void {
    this.instances = data;
    this.instanceCount = count;
    this.uploadInstances();
    this.requestRender();
  }

  /** Sizes the drawing buffer in physical pixels and remembers the device pixel ratio. */
  resize(widthPx: number, heightPx: number, dpr: number): void {
    if (this.canvas.width !== widthPx) this.canvas.width = widthPx;
    if (this.canvas.height !== heightPx) this.canvas.height = heightPx;
    this.dpr = dpr;
    this.requestRender();
  }

  /** Marks the scene dirty; at most one frame is scheduled however often this is called. */
  requestRender(): void {
    if (this.frameHandle !== null || this.contextLost) return;
    this.frameHandle = requestAnimationFrame(() => {
      this.frameHandle = null;
      this.render();
    });
  }

  /**
   * Renders `frames` frames back to back, waiting for the GPU after each one, and returns the
   * timing summary. Used for profiling (`?bench=N`), never in normal operation.
   */
  benchmark(frames: number): ReturnType<typeof summariseFrameTimes> {
    const samples: number[] = [];
    for (let i = 0; i < frames; i++) {
      const start = performance.now();
      this.render();
      // A one-pixel read blocks until the GPU has finished the frame; finish() alone may not.
      this.gl.readPixels(0, 0, 1, 1, this.gl.RGBA, this.gl.UNSIGNED_BYTE, syncPixel);
      samples.push(performance.now() - start);
    }
    return summariseFrameTimes(samples);
  }

  dispose(): void {
    if (this.frameHandle !== null) cancelAnimationFrame(this.frameHandle);
    this.frameHandle = null;
    this.canvas.removeEventListener('webglcontextlost', this.handleContextLost);
    this.canvas.removeEventListener('webglcontextrestored', this.handleContextRestored);
    this.deleteResources();
  }

  private render(): void {
    const r = this.resources;
    if (!r || this.contextLost) return;
    const start = performance.now();
    const gl = this.gl;
    const width = gl.drawingBufferWidth;
    const height = gl.drawingBufferHeight;
    const tilePx = this.camera.tileSize * this.dpr;

    gl.viewport(0, 0, width, height);
    gl.clearColor(this.clear[0], this.clear[1], this.clear[2], 1);
    gl.clear(gl.COLOR_BUFFER_BIT);

    if (this.instanceCount > 0 && tilePx > 0) {
      gl.useProgram(r.program);
      gl.uniform2f(r.uCamera, this.camera.x, this.camera.y);
      gl.uniform1f(r.uTilePx, tilePx);
      gl.uniform2f(r.uViewport, width, height);
      gl.uniform1f(r.uLinePx, gridLineWidthPx(this.dpr));
      gl.uniform1f(r.uLineAlpha, gridLineAlpha(tilePx));
      gl.uniform3f(r.uLineColour, this.clear[0], this.clear[1], this.clear[2]);
      gl.bindVertexArray(r.vao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, this.instanceCount);
      gl.bindVertexArray(null);
    }

    this.onFrame?.(performance.now() - start);
  }

  private createResources(): GpuResources {
    const gl = this.gl;
    const program = linkProgram(gl, colourVertexShader, colourFragmentShader);
    const vao = gl.createVertexArray();
    const quadBuffer = gl.createBuffer();
    const instanceBuffer = gl.createBuffer();

    gl.bindVertexArray(vao);

    gl.bindBuffer(gl.ARRAY_BUFFER, quadBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, UNIT_QUAD, gl.STATIC_DRAW);
    gl.enableVertexAttribArray(ATTR_CORNER);
    gl.vertexAttribPointer(ATTR_CORNER, 2, gl.FLOAT, false, 0, 0);

    gl.bindBuffer(gl.ARRAY_BUFFER, instanceBuffer);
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
    gl.bindBuffer(gl.ARRAY_BUFFER, null);

    return {
      program,
      vao,
      quadBuffer,
      instanceBuffer,
      uCamera: getUniform(gl, program, 'u_camera'),
      uTilePx: getUniform(gl, program, 'u_tile_px'),
      uViewport: getUniform(gl, program, 'u_viewport'),
      uLinePx: getUniform(gl, program, 'u_line_px'),
      uLineAlpha: getUniform(gl, program, 'u_line_alpha'),
      uLineColour: getUniform(gl, program, 'u_line_colour'),
    };
  }

  private uploadInstances(): void {
    const r = this.resources;
    if (!r || this.contextLost) return;
    const gl = this.gl;
    gl.bindBuffer(gl.ARRAY_BUFFER, r.instanceBuffer);
    gl.bufferData(gl.ARRAY_BUFFER, this.instances, gl.STATIC_DRAW);
    gl.bindBuffer(gl.ARRAY_BUFFER, null);
  }

  private deleteResources(): void {
    const r = this.resources;
    if (!r) return;
    const gl = this.gl;
    gl.deleteBuffer(r.quadBuffer);
    gl.deleteBuffer(r.instanceBuffer);
    gl.deleteVertexArray(r.vao);
    gl.deleteProgram(r.program);
    this.resources = null;
  }

  private readonly handleContextLost = (event: Event): void => {
    // Prevent the default so the browser may restore the context later.
    event.preventDefault();
    this.contextLost = true;
    this.resources = null;
    if (this.frameHandle !== null) cancelAnimationFrame(this.frameHandle);
    this.frameHandle = null;
  };

  private readonly handleContextRestored = (): void => {
    this.contextLost = false;
    this.resources = this.createResources();
    this.uploadInstances();
    this.requestRender();
  };
}
