/**
 * Square-crop maths for the `image_upload` island (media/docs/media-pipeline.md §2.1).
 *
 * A crop is a square `{x, y, size}` in the pixel space of the **EXIF-oriented original** — exactly
 * the bytes that are uploaded (or, when the client had to downscale an over-cap original, the
 * downscaled image that is uploaded instead). The crop UI keeps a fixed square viewport and moves
 * the image under it: panning moves the crop, zooming shrinks or grows it around an anchor. While
 * editing the values may be fractional; {@link finalCrop} turns them into the integers the server
 * expects, always fully inside the image and never smaller than the minimum side.
 */

export interface Crop {
  readonly x: number;
  readonly y: number;
  readonly size: number;
}

export interface ImageSize {
  readonly width: number;
  readonly height: number;
}

/** Smallest and largest crop side for an image: `[min(min_crop_px, short side), short side]`. */
export function cropRange(img: ImageSize, minCropPx: number): { min: number; max: number } {
  const max = Math.max(1, Math.min(img.width, img.height));
  return { min: Math.max(1, Math.min(minCropPx, max)), max };
}

/** The largest centred square — the server's own default when no crop is sent. */
export function centredCrop(img: ImageSize): Crop {
  const size = Math.max(1, Math.min(img.width, img.height));
  return { x: (img.width - size) / 2, y: (img.height - size) / 2, size };
}

const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v));

/** `c` with its size within {@link cropRange} and the square fully inside the image. */
export function clampCrop(c: Crop, img: ImageSize, minCropPx: number): Crop {
  const { min, max } = cropRange(img, minCropPx);
  const size = clamp(Number.isFinite(c.size) ? c.size : max, min, max);
  const x = clamp(Number.isFinite(c.x) ? c.x : 0, 0, img.width - size);
  const y = clamp(Number.isFinite(c.y) ? c.y : 0, 0, img.height - size);
  return { x, y, size };
}

/** Moves the crop by `(dx, dy)` source pixels, clamped. */
export function panCrop(c: Crop, dx: number, dy: number, img: ImageSize, minCropPx: number): Crop {
  return clampCrop({ x: c.x + dx, y: c.y + dy, size: c.size }, img, minCropPx);
}

/**
 * Resizes the crop to `size`, keeping the source point `anchor` at the same place in the viewport
 * (the pointer for wheel/pinch zoom, the centre for buttons and the slider), then clamps.
 */
export function zoomCropTo(
  c: Crop,
  size: number,
  img: ImageSize,
  minCropPx: number,
  anchor: { x: number; y: number } = { x: c.x + c.size / 2, y: c.y + c.size / 2 },
): Crop {
  const { min, max } = cropRange(img, minCropPx);
  const next = clamp(size, min, max);
  const u = (anchor.x - c.x) / c.size;
  const v = (anchor.y - c.y) / c.size;
  return clampCrop({ x: anchor.x - u * next, y: anchor.y - v * next, size: next }, img, minCropPx);
}

/** Zoom factor of a crop: 1 = the whole short side, larger = closer. */
export function zoomOf(c: Crop, img: ImageSize, minCropPx: number): number {
  return cropRange(img, minCropPx).max / c.size;
}

/** Largest zoom factor for an image (crop at the minimum side). */
export function maxZoom(img: ImageSize, minCropPx: number): number {
  const { min, max } = cropRange(img, minCropPx);
  return max / min;
}

/** Crop for a zoom factor (see {@link zoomOf}). */
export function zoomCropBy(
  c: Crop,
  zoom: number,
  img: ImageSize,
  minCropPx: number,
  anchor?: { x: number; y: number },
): Crop {
  const z = Math.max(zoom, Number.EPSILON);
  return zoomCropTo(c, cropRange(img, minCropPx).max / z, img, minCropPx, anchor);
}

/** Converts a distance in viewport CSS pixels into source pixels. */
export function viewToSource(c: Crop, viewportPx: number, d: number): number {
  return viewportPx > 0 ? (d * c.size) / viewportPx : 0;
}

/** The source point under viewport point `(vx, vy)` (viewport origin at the crop's top left). */
export function sourcePoint(
  c: Crop,
  viewportPx: number,
  vx: number,
  vy: number,
): { x: number; y: number } {
  return { x: c.x + viewToSource(c, viewportPx, vx), y: c.y + viewToSource(c, viewportPx, vy) };
}

/**
 * The integer crop sent to the server: size rounded and clamped to `[min, short side]`, origin
 * rounded and clamped so the square stays inside the image.
 */
export function finalCrop(c: Crop, img: ImageSize, minCropPx: number): Crop {
  const w = Math.floor(img.width);
  const h = Math.floor(img.height);
  const { min, max } = cropRange({ width: w, height: h }, minCropPx);
  const size = clamp(Math.round(c.size), Math.ceil(min), Math.floor(max));
  const x = clamp(Math.round(c.x), 0, w - size);
  const y = clamp(Math.round(c.y), 0, h - size);
  return { x, y, size };
}

/** A crop scaled by `factor` (e.g. from a full-size original to its downscaled upload). */
export function scaleCrop(c: Crop, factor: number): Crop {
  return { x: c.x * factor, y: c.y * factor, size: c.size * factor };
}
