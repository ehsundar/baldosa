/**
 * Wall shaders (tiles/docs/grid-and-rendering.md §6.2). Draw order: background (clear) → colour layer →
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

/**
 * Shared helper: signed distance (px) from `p` (relative to the box centre) to a box of half-size
 * `half_size` with corner radius `r`; negative inside.
 */
const roundedBox = `
float roundedBox(vec2 p, vec2 half_size, float r) {
  vec2 q = abs(p) - half_size + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}`;

/** Shared helper: coverage of a tile with rounded corners at `local` (0..1 across the tile). */
const tileCoverage = `${roundedBox}
float tileCoverage(vec2 local, float tilePx, float radiusPx) {
  float d = roundedBox((local - 0.5) * tilePx, vec2(0.5 * tilePx), radiusPx);
  return clamp(0.5 - d, 0.0, 1.0);
}`;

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
out vec2 v_local;
${toClip}

void main() {
  gl_Position = toClip(u_origin + vec2(a_tile) + a_corner, u_tile_px, u_viewport);
  v_colour = a_colour;
  v_local = a_corner;
}
`;

/** Tiles have slightly rounded corners (`u_radius_px`); output is premultiplied. */
export const colourFragmentShader = `#version 300 es
precision highp float;
uniform float u_tile_px;
uniform float u_radius_px;
in vec4 v_colour;
in vec2 v_local;
out vec4 o_colour;
${tileCoverage}
void main() {
  float a = tileCoverage(v_local, u_tile_px, u_radius_px);
  if (a <= 0.0) discard;
  o_colour = vec4(v_colour.rgb * a, a);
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
out vec2 v_local;
${toClip}

void main() {
  gl_Position = toClip(a_pos + a_corner, u_tile_px, u_viewport);
  v_local = a_corner;
  vec2 cell = vec2(float(a_slot.y % u_slots_per_row), float(a_slot.y / u_slots_per_row));
  // Inset by half a texel so linear filtering never samples a neighbouring slot.
  vec2 inside = clamp(a_corner, vec2(u_inset), vec2(1.0 - u_inset));
  v_uv = vec3((cell + inside) * u_slot_uv, float(a_slot.x));
}
`;

export const imageFragmentShader = `#version 300 es
precision highp float;
precision mediump sampler2DArray;
uniform sampler2DArray u_atlas;
uniform float u_tile_px;
uniform float u_radius_px;
in vec3 v_uv;
in vec2 v_local;
out vec4 o_colour;
${tileCoverage}
void main() {
  float a = tileCoverage(v_local, u_tile_px, u_radius_px);
  if (a <= 0.0) discard;
  o_colour = vec4(texture(u_atlas, v_uv).rgb * a, a);
}
`;

/**
 * The lifted tile (hover, or a finger resting on it): the tile drawn again, scaled up by `u_scale`
 * and raised by `u_rise_px`, over a soft shadow. One quad covers the tile and its shadow margin.
 * `u_pos` is the tile's top-left relative to the camera. With `u_has_image` it samples the atlas slot
 * (`u_layer`, `u_cell`), else it fills `u_colour`. Output is premultiplied.
 */
export const liftVertexShader = `#version 300 es
layout(location = ${ATTR_CORNER}) in vec2 a_corner;
uniform vec2 u_pos;
uniform float u_tile_px;
uniform vec2 u_viewport;
uniform float u_extent;      // half-size of the quad, in tiles, around the tile centre
out vec2 v_px;               // pixels from the tile centre
${toClip}
void main() {
  vec2 local = (a_corner * 2.0 - 1.0) * u_extent;
  gl_Position = toClip(u_pos + 0.5 + local, u_tile_px, u_viewport);
  v_px = local * u_tile_px;
}
`;

export const liftFragmentShader = `#version 300 es
precision highp float;
precision mediump sampler2DArray;
uniform sampler2DArray u_atlas;
uniform float u_tile_px;
uniform float u_radius_px;
uniform float u_scale;
uniform float u_rise_px;
uniform float u_shadow_dy_px;
uniform float u_shadow_blur_px;
uniform float u_shadow_alpha;
uniform float u_sheen;
uniform vec3 u_colour;
uniform bool u_has_image;
uniform float u_layer;
uniform vec2 u_cell;
uniform float u_slot_uv;
uniform float u_inset;
in vec2 v_px;
out vec4 o_colour;
${roundedBox}
void main() {
  vec2 half_size = vec2(0.5 * u_tile_px * u_scale);
  float r = u_radius_px * u_scale;
  vec2 p = v_px + vec2(0.0, u_rise_px);
  float d = roundedBox(p, half_size, r);
  float inside = clamp(0.5 - d, 0.0, 1.0);
  float sd = roundedBox(v_px - vec2(0.0, u_shadow_dy_px), half_size, r);
  float shadow = u_shadow_alpha * (1.0 - smoothstep(-u_shadow_blur_px * 0.5, u_shadow_blur_px, sd));
  vec2 uv = p / (2.0 * half_size) + 0.5;
  vec3 c = u_colour;
  if (u_has_image) {
    vec2 inner = clamp(uv, vec2(u_inset), vec2(1.0 - u_inset));
    c = texture(u_atlas, vec3((u_cell + inner) * u_slot_uv, u_layer)).rgb;
  }
  // A faint light from above, so the raised tile reads as glazed.
  c += u_sheen * (1.0 - uv.y) * 0.12;
  vec4 tile = vec4(c * inside, inside);
  o_colour = tile + vec4(0.0, 0.0, 0.0, shadow) * (1.0 - inside);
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
