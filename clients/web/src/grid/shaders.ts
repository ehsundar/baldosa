/**
 * Wall shaders (docs/03-grid-and-rendering.md §6.2). Draw order: background (clear) → colour layer →
 * image layer → grid lines → selection.
 *
 * Positions reach the GPU relative to the camera (computed in f64 on the CPU), so f32 suffices.
 * Screen space: the camera centre is the middle of the viewport, y grows downwards.
 */
export const ATTR_CORNER = 0;
export const ATTR_TILE = 1;
export const ATTR_COLOUR = 2;
export const ATTR_POS = 3;
export const ATTR_SLOT = 4;

/** Shared helper: world units relative to the camera → clip space. */
const toClip = `
vec4 toClip(vec2 rel, float tilePx, vec2 viewport) {
  vec2 clip = rel * tilePx / (viewport * 0.5);
  return vec4(clip.x, -clip.y, 0.0, 1.0);
}`;

/** Colour layer: one instanced draw per chunk; `u_origin` is the chunk's origin minus the camera. */
export const colourVertexShader = `#version 300 es
layout(location = ${ATTR_CORNER}) in vec2 a_corner;
layout(location = ${ATTR_TILE}) in ivec2 a_tile;     // tile position inside the chunk
layout(location = ${ATTR_COLOUR}) in vec4 a_colour;  // rgba8, normalised

uniform vec2 u_origin;
uniform float u_tile_px;
uniform vec2 u_viewport;

out vec4 v_colour;
${toClip}

void main() {
  gl_Position = toClip(u_origin + vec2(a_tile) + a_corner, u_tile_px, u_viewport);
  v_colour = a_colour;
}
`;

export const colourFragmentShader = `#version 300 es
precision mediump float;
in vec4 v_colour;
out vec4 o_colour;
void main() {
  o_colour = v_colour;
}
`;

/** Image layer: per-instance tile position (relative to the camera) and atlas layer / slot. */
export const imageVertexShader = `#version 300 es
layout(location = ${ATTR_CORNER}) in vec2 a_corner;
layout(location = ${ATTR_POS}) in vec2 a_pos;
layout(location = ${ATTR_SLOT}) in uvec2 a_slot;     // (layer, slot)

uniform float u_tile_px;
uniform vec2 u_viewport;
uniform uint u_slots_per_row;
uniform float u_slot_uv;     // slot edge as a fraction of the layer edge
uniform float u_inset;       // half a texel, as a fraction of the slot edge

out vec3 v_uv;
${toClip}

void main() {
  gl_Position = toClip(a_pos + a_corner, u_tile_px, u_viewport);
  vec2 cell = vec2(float(a_slot.y % u_slots_per_row), float(a_slot.y / u_slots_per_row));
  // Inset by half a texel so linear filtering never samples a neighbouring slot.
  vec2 inside = clamp(a_corner, vec2(u_inset), vec2(1.0 - u_inset));
  v_uv = vec3((cell + inside) * u_slot_uv, float(a_slot.x));
}
`;

export const imageFragmentShader = `#version 300 es
precision mediump float;
precision mediump sampler2DArray;
uniform sampler2DArray u_atlas;
in vec3 v_uv;
out vec4 o_colour;
void main() {
  o_colour = vec4(texture(u_atlas, v_uv).rgb, 1.0);
}
`;

/** Full-screen triangle for the grid lines. */
export const fullscreenVertexShader = `#version 300 es
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
`;

/**
 * Grid lines on every tile's top and left edge (so neighbours share one line), faded in by
 * `u_line_alpha`. `u_cam_frac` is the camera's fractional part, keeping the maths small.
 */
export const linesFragmentShader = `#version 300 es
precision highp float;
uniform vec2 u_cam_frac;
uniform float u_tile_px;
uniform vec2 u_viewport;
uniform float u_line_px;
uniform float u_line_alpha;
uniform vec3 u_line_colour;
out vec4 o_colour;
void main() {
  vec2 screen = vec2(gl_FragCoord.x, u_viewport.y - gl_FragCoord.y);
  vec2 world = u_cam_frac + (screen - u_viewport * 0.5) / u_tile_px;
  vec2 edge = fract(world) * u_tile_px;
  float on = step(min(edge.x, edge.y), u_line_px);
  if (on * u_line_alpha <= 0.0) discard;
  o_colour = vec4(u_line_colour * u_line_alpha, u_line_alpha);
}
`;

/** Selection: an outline just inside one tile. */
export const selectionVertexShader = `#version 300 es
layout(location = ${ATTR_CORNER}) in vec2 a_corner;
uniform vec2 u_pos;
uniform float u_tile_px;
uniform vec2 u_viewport;
out vec2 v_local;
${toClip}
void main() {
  gl_Position = toClip(u_pos + a_corner, u_tile_px, u_viewport);
  v_local = a_corner;
}
`;

export const selectionFragmentShader = `#version 300 es
precision highp float;
uniform float u_tile_px;
uniform float u_border_px;
uniform vec4 u_colour;
in vec2 v_local;
out vec4 o_colour;
void main() {
  vec2 px = v_local * u_tile_px;
  float d = min(min(px.x, px.y), min(u_tile_px - px.x, u_tile_px - px.y));
  if (d > u_border_px) discard;
  o_colour = vec4(u_colour.rgb * u_colour.a, u_colour.a);
}
`;
