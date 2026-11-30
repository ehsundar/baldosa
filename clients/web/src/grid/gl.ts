/**
 * Thin, hand-written WebGL2 helpers (ADR-0007: no rendering library).
 * Everything here is stateless; resource ownership stays with the renderer.
 */

export class GlError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'GlError';
  }
}

/** Requests a WebGL2 context tuned for a 2D tile wall, or `null` if WebGL2 is unavailable. */
export function getWebGl2Context(canvas: HTMLCanvasElement): WebGL2RenderingContext | null {
  return canvas.getContext('webgl2', {
    alpha: false,
    antialias: false,
    depth: false,
    stencil: false,
    premultipliedAlpha: true,
    preserveDrawingBuffer: false,
    powerPreference: 'default',
  });
}

export function compileShader(
  gl: WebGL2RenderingContext,
  type: GLenum,
  source: string,
): WebGLShader {
  const shader = gl.createShader(type);
  if (!shader) throw new GlError('Could not create shader.');
  gl.shaderSource(shader, source);
  gl.compileShader(shader);
  if (!(gl.getShaderParameter(shader, gl.COMPILE_STATUS) as boolean)) {
    const log = gl.getShaderInfoLog(shader) ?? '(no log)';
    gl.deleteShader(shader);
    throw new GlError(`Shader compilation failed: ${log}`);
  }
  return shader;
}

export function linkProgram(
  gl: WebGL2RenderingContext,
  vertexSource: string,
  fragmentSource: string,
): WebGLProgram {
  const vs = compileShader(gl, gl.VERTEX_SHADER, vertexSource);
  const fs = compileShader(gl, gl.FRAGMENT_SHADER, fragmentSource);
  const program = gl.createProgram();
  gl.attachShader(program, vs);
  gl.attachShader(program, fs);
  gl.linkProgram(program);
  // Shaders can be flagged for deletion once linked; the program keeps them alive.
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!(gl.getProgramParameter(program, gl.LINK_STATUS) as boolean)) {
    const log = gl.getProgramInfoLog(program) ?? '(no log)';
    gl.deleteProgram(program);
    throw new GlError(`Program link failed: ${log}`);
  }
  return program;
}

export function getUniform(
  gl: WebGL2RenderingContext,
  program: WebGLProgram,
  name: string,
): WebGLUniformLocation {
  const location = gl.getUniformLocation(program, name);
  if (!location) throw new GlError(`Uniform ${name} not found.`);
  return location;
}

/** Parses `#rrggbb` into normalised floats for `clearColor`. */
export function hexToRgbFloat(hex: string): [number, number, number] {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  if (!m) throw new GlError(`Invalid colour ${hex}.`);
  return [
    parseInt(m[1] ?? '0', 16) / 255,
    parseInt(m[2] ?? '0', 16) / 255,
    parseInt(m[3] ?? '0', 16) / 255,
  ];
}
