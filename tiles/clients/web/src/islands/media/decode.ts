/**
 * Browser image plumbing for the `image_upload` island: decoding a picked file (with its EXIF
 * orientation applied, so pixel coordinates are "what the user sees", docs/08 §2.1), downscaling an
 * over-cap original before upload, and small crop thumbnails for pictures still in flight.
 */
import type { Crop } from './crop';

export interface Decoded {
  /** Drawable source in oriented pixel space. */
  readonly source: CanvasImageSource;
  readonly width: number;
  readonly height: number;
  /** Frees decoder memory. */
  close(): void;
}

/** Decodes `blob`; `createImageBitmap` applies EXIF orientation (`imageOrientation: 'from-image'`). */
export async function decodeImage(blob: Blob): Promise<Decoded> {
  if (typeof createImageBitmap === 'function') {
    const bitmap = await createImageBitmap(blob, { imageOrientation: 'from-image' });
    return {
      source: bitmap,
      width: bitmap.width,
      height: bitmap.height,
      close: () => {
        bitmap.close();
      },
    };
  }
  // Fallback: an <img> (also oriented, `image-orientation: from-image` is the default).
  const url = URL.createObjectURL(blob);
  try {
    const img = new Image();
    img.decoding = 'async';
    img.src = url;
    await img.decode();
    return {
      source: img,
      width: img.naturalWidth,
      height: img.naturalHeight,
      close: () => undefined,
    };
  } finally {
    URL.revokeObjectURL(url);
  }
}

type AnyCanvas = OffscreenCanvas | HTMLCanvasElement;

function makeCanvas(w: number, h: number): AnyCanvas {
  if (typeof OffscreenCanvas === 'function') return new OffscreenCanvas(w, h);
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
}

async function toBlob(canvas: AnyCanvas, type: string, quality: number): Promise<Blob> {
  if ('convertToBlob' in canvas) return canvas.convertToBlob({ type, quality });
  return new Promise((resolve, reject) => {
    canvas.toBlob(
      (b) => {
        if (b) resolve(b);
        else reject(new Error('Encoding the picture failed.'));
      },
      type,
      quality,
    );
  });
}

/** Under a picture with transparent parts. */
const PAPER = '#ffffff';

/** JPEG/WebP quality for a downscaled original: high, the worker re-encodes anyway. */
const REENCODE_QUALITY = 0.92;

/**
 * Re-encodes `img` at `width × height` (never larger) in `type` (JPEG for anything but PNG/WebP).
 * The result carries no metadata, and its pixels are already oriented.
 */
export async function downscale(
  img: Decoded,
  width: number,
  height: number,
  type: string,
): Promise<{ blob: Blob; decoded: Decoded }> {
  const w = Math.min(width, img.width);
  const h = Math.min(height, img.height);
  const canvas = makeCanvas(w, h);
  const ctx = canvas.getContext('2d') as
    CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
  if (!ctx) throw new Error('No 2D canvas.');
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(img.source, 0, 0, w, h);
  const outType = type === 'image/png' || type === 'image/webp' ? type : 'image/jpeg';
  const blob = await toBlob(canvas, outType, REENCODE_QUALITY);
  return { blob, decoded: { source: canvas, width: w, height: h, close: () => undefined } };
}

/** `img` a quarter turn to the right. */
export function turned(img: Decoded): Decoded {
  const canvas = makeCanvas(img.height, img.width);
  const ctx = canvas.getContext('2d') as
    CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
  if (!ctx) throw new Error('No 2D canvas.');
  ctx.translate(img.height, 0);
  ctx.rotate(Math.PI / 2);
  ctx.drawImage(img.source, 0, 0);
  return { source: canvas, width: img.height, height: img.width, close: () => undefined };
}

/** The cropped square as a picture of its own, at most `maxPx` wide. */
export async function cropPicture(img: Decoded, crop: Crop, maxPx: number): Promise<Blob> {
  const px = Math.min(crop.size, maxPx);
  const canvas = makeCanvas(px, px);
  const ctx = canvas.getContext('2d') as
    CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
  if (!ctx) throw new Error('No 2D canvas.');
  ctx.imageSmoothingQuality = 'high';
  // JPEG has no transparency: those parts are white.
  ctx.fillStyle = PAPER;
  ctx.fillRect(0, 0, px, px);
  ctx.drawImage(img.source, crop.x, crop.y, crop.size, crop.size, 0, 0, px, px);
  return toBlob(canvas, 'image/jpeg', REENCODE_QUALITY);
}

/** The cropped square at `px × px`, for the wall to draw. */
export async function cropBitmap(img: Decoded, crop: Crop, px: number): Promise<ImageBitmap> {
  const canvas = makeCanvas(px, px);
  const ctx = canvas.getContext('2d') as
    CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
  if (!ctx) throw new Error('No 2D canvas.');
  ctx.fillStyle = PAPER;
  ctx.fillRect(0, 0, px, px);
  ctx.drawImage(img.source, crop.x, crop.y, crop.size, crop.size, 0, 0, px, px);
  return await createImageBitmap(canvas);
}

/** An object URL of the cropped square at `px × px` (revoke it when done). */
export async function cropThumbnail(img: Decoded, crop: Crop, px: number): Promise<string> {
  const canvas = makeCanvas(px, px);
  const ctx = canvas.getContext('2d') as
    CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null;
  if (!ctx) throw new Error('No 2D canvas.');
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(img.source, crop.x, crop.y, crop.size, crop.size, 0, 0, px, px);
  return URL.createObjectURL(await toBlob(canvas, 'image/webp', REENCODE_QUALITY));
}

/** The first bytes of a blob (for type sniffing). */
export async function headBytes(blob: Blob, n: number): Promise<Uint8Array> {
  return new Uint8Array(await blob.slice(0, n).arrayBuffer());
}
