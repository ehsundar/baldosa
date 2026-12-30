/**
 * Wall shaders (tiles/docs/grid-and-rendering.md §6.2). Draw order: night (clear) → unlit tiles → colour
 * layer → image layer → the tile under a finger → the tile in the spotlight.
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

/**
 * Shared helpers: coverage of a tile with rounded corners and half the gap to its neighbours on each
 * side, at `local` (0..1 across the tile and its gap), and the wall's dimming towards night.
 */
const tileCoverage = `${roundedBox}
uniform float u_gap_px;
uniform float u_dim;
uniform vec3 u_night;
float tileCoverage(vec2 local, float tilePx, float radiusPx) {
  float d = roundedBox((local - 0.5) * tilePx, vec2(0.5 * (tilePx - u_gap_px)), radiusPx);
  return clamp(0.5 - d, 0.0, 1.0);
}
vec3 dimmed(vec3 c) { return mix(u_night, c, u_dim); }`;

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
  o_colour = vec4(dimmed(v_colour.rgb) * a, a);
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
uniform float u_picture;     // the picture's share of the tile's edge (the rest is gap)

flat out vec3 v_cell;         // slot column, row and layer
out vec2 v_inside;
out vec2 v_local;
${toClip}

void main() {
  gl_Position = toClip(a_pos + a_corner, u_tile_px, u_viewport);
  v_local = a_corner;
  vec2 cell = vec2(float(a_slot.y % u_slots_per_row), float(a_slot.y / u_slots_per_row));
  vec2 inside = (a_corner - 0.5) / u_picture + 0.5;
  v_inside = inside;
  v_cell = vec3(cell, float(a_slot.x));
}
`;

export const imageFragmentShader = `#version 300 es
precision highp float;
precision mediump sampler2DArray;
uniform sampler2DArray u_atlas;
uniform float u_tile_px;
uniform float u_radius_px;
uniform float u_slot_uv;
uniform float u_inset;
uniform float u_alpha;       // far out a tile is its main colour; the picture fades in
flat in vec3 v_cell;
in vec2 v_inside;
in vec2 v_local;
out vec4 o_colour;
${tileCoverage}
void main() {
  float a = tileCoverage(v_local, u_tile_px, u_radius_px) * u_alpha;
  if (a <= 0.0) discard;
  // Inset by half a texel so linear filtering never samples a neighbouring slot.
  vec2 inside = clamp(v_inside, vec2(u_inset), vec2(1.0 - u_inset));
  vec3 uv = vec3((v_cell.xy + inside) * u_slot_uv, v_cell.z);
  o_colour = vec4(dimmed(texture(u_atlas, uv).rgb) * a, a);
}
`;

/**
 * One tile drawn again over the wall: the one under a finger (a little larger, over a soft shadow), or
 * the one in the spotlight (gold ring and glow, undimmed). `u_pos` is its top-left relative to the
 * camera. With `u_has_image` it samples the atlas slot (`u_layer`, `u_cell`), else it fills `u_colour`;
 * `u_plus` draws a plus on it: put your picture here. Output is premultiplied.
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
uniform float u_picture_px;  // the tile without its gap
uniform float u_radius_px;
uniform float u_scale;
uniform float u_shadow_dy_px;
uniform float u_shadow_blur_px;
uniform float u_shadow_alpha;
uniform float u_ring;        // 0..1: the gold ring
uniform float u_ring_px;     // its width, and that of the dark line inside it
uniform float u_glow;        // 0..1
uniform float u_glow_px;
uniform float u_plus;        // 0..1
uniform vec3 u_night;
uniform vec3 u_gold;
uniform vec3 u_colour;
uniform bool u_has_image;
uniform float u_layer;
uniform vec2 u_cell;
uniform float u_slot_uv;
uniform float u_inset;
in vec2 v_px;
out vec4 o_colour;
${roundedBox}
vec4 over(vec3 c, float a, vec4 under) { return vec4(c * a, a) + under * (1.0 - a); }
float bar(vec2 p, vec2 half_size) {
  return clamp(0.5 - roundedBox(p, half_size, min(half_size.x, half_size.y)), 0.0, 1.0);
}
void main() {
  vec2 half_size = vec2(0.5 * u_picture_px * u_scale);
  float r = u_radius_px * u_scale;
  float d = roundedBox(v_px, half_size, r);
  float sd = roundedBox(v_px - vec2(0.0, u_shadow_dy_px), half_size, r);
  float shadow = u_shadow_alpha * (1.0 - smoothstep(-u_shadow_blur_px * 0.5, u_shadow_blur_px, sd));
  vec4 o = vec4(0.0, 0.0, 0.0, shadow);
  float glow = 1.0 - smoothstep(0.0, u_glow_px, d - 2.0 * u_ring_px);
  o = over(u_gold, 0.42 * u_glow * glow * glow, o);
  o = over(u_gold, u_ring * clamp(0.5 - (d - 2.0 * u_ring_px), 0.0, 1.0), o);
  o = over(u_night, u_ring * clamp(0.5 - (d - u_ring_px), 0.0, 1.0), o);
  vec3 c = u_colour;
  if (u_has_image) {
    vec2 inner = clamp(v_px / (2.0 * half_size) + 0.5, vec2(u_inset), vec2(1.0 - u_inset));
    c = texture(u_atlas, vec3((u_cell + inner) * u_slot_uv, u_layer)).rgb;
  }
  if (u_plus > 0.0) {
    // The icon's plus (14 of 24 units, 1.8 thick) at 30 % of the tile.
    float unit = u_picture_px * u_scale * 0.3 / 24.0;
    vec2 arm = vec2(7.0, 0.9) * unit;
    c = mix(c, u_gold, u_plus * max(bar(v_px, arm), bar(v_px, arm.yx)));
  }
  o_colour = over(c, clamp(0.5 - d, 0.0, 1.0), o);
}
`;

/** Full-screen triangle for the unlit tiles. */
export const fullscreenVertexShader = `#version 300 es
void main() {
  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
`;

/**
 * Every tile unlit, on night: what is free, or has not loaded yet, looks like this. `u_cam_frac` is the
 * camera's fractional part, keeping the maths small.
 */
export const unlitFragmentShader = `#version 300 es
precision highp float;
uniform vec2 u_cam_frac;
uniform float u_tile_px;
uniform vec2 u_viewport;
uniform float u_radius_px;
uniform vec3 u_colour;
out vec4 o_colour;
${tileCoverage}
void main() {
  vec2 screen = vec2(gl_FragCoord.x, u_viewport.y - gl_FragCoord.y);
  vec2 world = u_cam_frac + (screen - u_viewport * 0.5) / u_tile_px;
  float a = tileCoverage(fract(world), u_tile_px, u_radius_px);
  if (a <= 0.0) discard;
  o_colour = vec4(dimmed(u_colour) * a, a);
}
`;
