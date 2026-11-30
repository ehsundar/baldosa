/**
 * An in-browser stand-in for the media endpoints and the presigned `PUT`, used in fixture mode
 * (`?fixture=N`) so the `image_upload` island can be exercised end to end without a server or bucket.
 * The "worker" crops the uploaded bytes on a canvas, after a short delay, and reports the average
 * colour as the accent. Never used against a real server.
 */
import type { Crop } from '../islands/media/crop';
import type { ImageInfo, MediaApi, Submitted, UploadSlot } from '../islands/media/api';
import type { PutFn } from '../islands/media/put';

/** Simulated network and processing times. */
const PUT_MS = 1200;
const PUT_STEPS = 12;
const PROCESS_MS = 1500;
const VARIANT_PX = 256;

interface Stored {
  blob: Blob | null;
}

interface FakeImage {
  status: ImageInfo['status'];
  accent: string | null;
  url: string | null;
  failure: string | null;
  original: Blob | null;
}

const hex = (v: number): string => Math.round(v).toString(16).padStart(2, '0').toUpperCase();

async function render(
  blob: Blob,
  crop: Crop | null,
  fill: string | null,
): Promise<{ url: string; accent: string }> {
  const canvas = new OffscreenCanvas(VARIANT_PX, VARIANT_PX);
  const ctx = canvas.getContext('2d');
  if (!ctx) throw new Error('No 2D canvas.');
  if (fill) {
    ctx.fillStyle = fill;
    ctx.fillRect(0, 0, VARIANT_PX, VARIANT_PX);
    ctx.fillStyle = 'rgb(255 255 255 / 40%)';
    ctx.beginPath();
    ctx.arc(VARIANT_PX / 2, VARIANT_PX / 2, VARIANT_PX * 0.3, 0, Math.PI * 2);
    ctx.fill();
  } else {
    const bitmap = await createImageBitmap(blob, { imageOrientation: 'from-image' });
    const c = crop ?? {
      x: (bitmap.width - Math.min(bitmap.width, bitmap.height)) / 2,
      y: (bitmap.height - Math.min(bitmap.width, bitmap.height)) / 2,
      size: Math.min(bitmap.width, bitmap.height),
    };
    ctx.drawImage(bitmap, c.x, c.y, c.size, c.size, 0, 0, VARIANT_PX, VARIANT_PX);
    bitmap.close();
  }
  const one = new OffscreenCanvas(1, 1);
  const o = one.getContext('2d');
  o?.drawImage(canvas, 0, 0, 1, 1);
  const [r = 0, g = 0, b = 0] = o?.getImageData(0, 0, 1, 1).data ?? [];
  const out = await canvas.convertToBlob({ type: 'image/webp', quality: 0.85 });
  return { url: URL.createObjectURL(out), accent: `#${hex(r)}${hex(g)}${hex(b)}` };
}

export class FakeMedia {
  private readonly uploads = new Map<string, Stored>();
  private readonly images = new Map<string, FakeImage>();
  private seq = 0;

  private id(prefix: string): string {
    this.seq += 1;
    return `${prefix}-${Date.now().toString(36)}-${this.seq}`;
  }

  private process(imageId: string, original: Blob, crop: Crop): void {
    const img: FakeImage = {
      status: 'processing',
      accent: null,
      url: null,
      failure: null,
      original,
    };
    this.images.set(imageId, img);
    setTimeout(() => {
      render(original, crop, null)
        .then(({ url, accent }) => {
          Object.assign(img, { status: 'ready', url, accent });
        })
        .catch(() => {
          Object.assign(img, { status: 'failed', failure: "This file isn't a supported image." });
        });
    }, PROCESS_MS);
  }

  readonly api: MediaApi = {
    createUpload: (contentType: string): Promise<UploadSlot> => {
      const uploadId = this.id('upload');
      this.uploads.set(uploadId, { blob: null });
      return Promise.resolve({
        uploadId,
        putUrl: `https://fixture.invalid/private/incoming/${uploadId}`,
        headers: { 'Content-Type': contentType },
        expiresAt: Date.now() + 15 * 60_000,
      });
    },
    completeUpload: (uploadId: string, crop: Crop): Promise<Submitted> => {
      const blob = this.uploads.get(uploadId)?.blob;
      if (!blob) return Promise.reject(new Error('Nothing was uploaded.'));
      const imageId = this.id('image');
      this.process(imageId, blob, crop);
      return Promise.resolve({ imageId, status: 'processing' });
    },
    image: async (imageId: string): Promise<ImageInfo> => {
      let img = this.images.get(imageId);
      if (!img) {
        // An id from a fixture document: a synthetic picture in a colour derived from the id.
        let h = 0;
        for (const ch of imageId) h = (h * 31 + ch.charCodeAt(0)) % 360;
        const { url, accent } = await render(new Blob(), null, `hsl(${h} 60% 45%)`);
        img = { status: 'ready', accent, url, failure: null, original: null };
        this.images.set(imageId, img);
      }
      return {
        id: imageId,
        status: img.status,
        failureReason: img.failure,
        accent: img.accent,
        urls: img.url ? new Map([[VARIANT_PX, img.url]]) : new Map(),
      };
    },
    recrop: (imageId: string, crop: Crop): Promise<Submitted> => {
      const original = this.images.get(imageId)?.original;
      if (!original) return Promise.reject(new Error('No original.'));
      const next = this.id('image');
      this.process(next, original, crop);
      return Promise.resolve({ imageId: next, status: 'processing' });
    },
  };

  /** Simulated `PUT` with progress events; honours cancellation. */
  readonly put: PutFn = (req) =>
    new Promise<void>((resolve, reject) => {
      const uploadId = req.url.split('/').at(-1) ?? '';
      const stored = this.uploads.get(uploadId);
      let step = 0;
      const timer = setInterval(() => {
        step += 1;
        req.onProgress?.(Math.round((req.body.size * step) / PUT_STEPS), req.body.size);
        if (step >= PUT_STEPS) {
          clearInterval(timer);
          if (stored) stored.blob = req.body;
          resolve();
        }
      }, PUT_MS / PUT_STEPS);
      req.signal?.addEventListener(
        'abort',
        () => {
          clearInterval(timer);
          reject(new DOMException('Upload cancelled.', 'AbortError'));
        },
        { once: true },
      );
    });
}
