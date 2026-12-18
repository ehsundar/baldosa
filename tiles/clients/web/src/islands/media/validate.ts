/**
 * Client-side checks of a picked file against the image caps (tiles/docs/limits.md §2). They are a
 * courtesy — the server re-checks everything — and each message names the cap it enforces.
 *
 * Caps come from the island props (`accepted_types`, `max_bytes`, `min_crop_px`, all from
 * `[limits.images]`) and from `/v1/config` `limits.images` (`max_original_side_px`,
 * `max_original_megapixels`), never from constants here.
 */

export interface ImageRules {
  /** Accepted MIME types (`accepted_types`). */
  readonly acceptedTypes: readonly string[];
  /** Largest original file in bytes (`max_bytes`). */
  readonly maxBytes: number;
  /** Smallest square crop side in source pixels (`min_crop_px`). */
  readonly minCropPx: number;
  /** Longest original side (`max_original_side_px`); `null` = unknown, not checked. */
  readonly maxSidePx: number | null;
  /** Most original megapixels (`max_original_megapixels`, 1 MP = 1 000 000 px); `null` = unknown. */
  readonly maxMegapixels: number | null;
}

export interface PickedFile {
  readonly name: string;
  readonly type: string;
  readonly size: number;
}

const BYTES_PER_MB = 1024 * 1024;
const PIXELS_PER_MEGAPIXEL = 1_000_000;

/** `26214400` → `"25 MB"` (binary units, as the caps are written). */
export function formatBytes(bytes: number): string {
  const [value, unit] =
    bytes >= BYTES_PER_MB
      ? [bytes / BYTES_PER_MB, 'MB']
      : bytes >= 1024
        ? [bytes / 1024, 'KB']
        : [bytes, 'bytes'];
  return `${Number.isInteger(value) ? value : value.toFixed(1)} ${unit}`;
}

/** `["image/jpeg", "image/png"]` → `"JPEG or PNG"`. */
export function formatTypes(types: readonly string[]): string {
  const names = types.map((t) => {
    const sub = t.split('/')[1] ?? t;
    return sub === 'webp' ? 'WebP' : sub.toUpperCase();
  });
  if (names.length <= 1) return names.join('');
  return `${names.slice(0, -1).join(', ')} or ${names.at(-1) ?? ''}`;
}

/**
 * The real type of an image from its first bytes (JPEG, PNG, WebP), else `null`. The server checks
 * magic bytes too; sniffing here sends the right `content_type` when the browser reports none.
 */
export function sniffImageType(head: Uint8Array): string | null {
  const b = (i: number): number => head[i] ?? -1;
  if (b(0) === 0xff && b(1) === 0xd8 && b(2) === 0xff) return 'image/jpeg';
  if (
    b(0) === 0x89 &&
    b(1) === 0x50 &&
    b(2) === 0x4e &&
    b(3) === 0x47 &&
    b(4) === 0x0d &&
    b(5) === 0x0a &&
    b(6) === 0x1a &&
    b(7) === 0x0a
  ) {
    return 'image/png';
  }
  const ascii = (from: number, text: string): boolean =>
    Array.from({ length: text.length }, (_, i) => text.charCodeAt(i)).every(
      (code, i) => b(from + i) === code,
    );
  if (ascii(0, 'RIFF') && ascii(8, 'WEBP')) return 'image/webp';
  return null;
}

/** Bytes needed by {@link sniffImageType}. */
export const SNIFF_BYTES = 12;

/** The content type to upload as: the sniffed type wins over the declared one. */
export function contentTypeOf(file: PickedFile, sniffed: string | null): string {
  return sniffed ?? file.type;
}

/** File-level checks (type and size); `null` when acceptable. */
export function checkFile(file: PickedFile, contentType: string, rules: ImageRules): string | null {
  if (!rules.acceptedTypes.includes(contentType)) {
    const heic = /hei[cf]/iu.test(contentType) || /\.hei[cf]$/iu.test(file.name);
    return heic
      ? `HEIC pictures are not supported here. Save it as ${formatTypes(rules.acceptedTypes)} and try again.`
      : `This file isn't a supported picture. Use ${formatTypes(rules.acceptedTypes)}.`;
  }
  if (file.size <= 0) return 'This file is empty.';
  if (file.size > rules.maxBytes) {
    return `This picture is too large. Up to ${formatBytes(rules.maxBytes)} per picture.`;
  }
  return null;
}

export type DimensionCheck =
  | { readonly ok: true; readonly scale: number; readonly width: number; readonly height: number }
  | { readonly ok: false; readonly message: string };

/**
 * Checks decoded (EXIF-oriented) dimensions. An original over the side or megapixel cap is
 * downscaled before upload (docs/08 §2.1: optional, never upscale): `scale` < 1 and the target
 * `width`/`height` say by how much. Too small for the minimum crop is an error.
 */
export function checkDimensions(width: number, height: number, rules: ImageRules): DimensionCheck {
  if (!(width > 0 && height > 0)) {
    return { ok: false, message: "This file isn't a supported picture." };
  }
  let scale = 1;
  if (rules.maxSidePx !== null && Math.max(width, height) > rules.maxSidePx) {
    scale = Math.min(scale, rules.maxSidePx / Math.max(width, height));
  }
  if (rules.maxMegapixels !== null) {
    const maxPixels = rules.maxMegapixels * PIXELS_PER_MEGAPIXEL;
    if (width * height > maxPixels)
      scale = Math.min(scale, Math.sqrt(maxPixels / (width * height)));
  }
  const w = scale < 1 ? Math.floor(width * scale) : width;
  const h = scale < 1 ? Math.floor(height * scale) : height;
  if (Math.min(w, h) < rules.minCropPx) {
    return {
      ok: false,
      message: `This picture is too small. Its shorter side needs at least ${rules.minCropPx} px.`,
    };
  }
  return { ok: true, scale: scale < 1 ? Math.min(w / width, h / height) : 1, width: w, height: h };
}
