/**
 * Colour-layer shaders (docs/03-grid-and-rendering.md §6.2).
 *
 * Attribute locations are fixed so the VAO set-up in the renderer does not need to look them up.
 * Positions reach the GPU relative to the camera, so f32 precision is enough even though the
 * camera itself is kept in f64 on the CPU.
 */
export const ATTR_CORNER = 0;
export const ATTR_TILE = 1;
export const ATTR_COLOUR = 2;

export const colourVertexShader = `#version 300 es
layout(location = ${ATTR_CORNER}) in vec2 a_corner;   // unit quad corner in [0, 1]^2
layout(location = ${ATTR_TILE}) in ivec2 a_tile;      // integer tile coordinates
layout(location = ${ATTR_COLOUR}) in vec4 a_colour;   // rgba8, normalised

uniform vec2 u_camera;    // camera centre in world units (y grows downwards)
uniform float u_tile_px;  // on-screen tile size in physical pixels
uniform vec2 u_viewport;  // drawing-buffer size in physical pixels

out vec4 v_colour;
out vec2 v_local;         // position inside the tile in [0, 1]^2

void main() {
  vec2 px = (vec2(a_tile) - u_camera + a_corner) * u_tile_px;
  vec2 clip = px / (u_viewport * 0.5);
  gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
  v_colour = a_colour;
  v_local = a_corner;
}
`;

export const colourFragmentShader = `#version 300 es
precision highp float;

uniform float u_tile_px;    // on-screen tile size in physical pixels
uniform float u_line_px;    // grid-line width in whole physical pixels
uniform float u_line_alpha; // grid-line opacity; 0 when zoomed out
uniform vec3 u_line_colour;

in vec4 v_colour;
in vec2 v_local;
out vec4 o_colour;

void main() {
  // One line per tile on its top and left edges, so neighbours share a single line.
  vec2 edge = v_local * u_tile_px;
  float onLine = step(min(edge.x, edge.y), u_line_px);
  o_colour = vec4(mix(v_colour.rgb, u_line_colour, onLine * u_line_alpha), v_colour.a);
}
`;
