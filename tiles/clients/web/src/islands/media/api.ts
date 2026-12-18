/**
 * The media endpoints the `image_upload` island uses (cms/docs/content-templates.md §0, §7), behind one
 * small adapter so names and shapes can be aligned with the server in one place. They are the CMS's:
 * the gateway's `cms_content` mount sends the app's `/v1/media/*` to it (ADR-0029).
 *
 * | Step | Request | Response |
 * |---|---|---|
 * | Upload slot | `POST /v1/media/uploads {content_type, size_bytes}` | `{upload_id, put_url, headers, expires_at}` |
 * | Bytes | `PUT put_url` with exactly `headers` (see `put.ts`) | 2xx |
 * | Complete | `POST /v1/media/uploads/{id}/complete {crop: {x, y, size}}` | `202 {image_id, status: "processing"}` |
 * | Status | `GET /v1/media/images/{id}` | `{status, failure_reason?, accent_color?, urls?}` |
 * | Re-crop | `POST /v1/media/images/{id}/recrop {crop}` | `{image_id, status}` (a new image) |
 *
 * Responses are parsed defensively; anything malformed is a `DocumentError`.
 */
import { DocumentError, type ApiClient } from '../../api';
import { safeColour } from '@ehsandar/bui';
import { safeMediaUrl } from '@ehsandar/bui';
import type { Crop } from './crop';

export interface UploadSlot {
  readonly uploadId: string;
  readonly putUrl: string;
  /** Headers the `PUT` must carry, exactly (e.g. `Content-Type`). */
  readonly headers: Readonly<Record<string, string>>;
  /** Slot expiry (epoch ms); `null` when the server did not say. */
  readonly expiresAt: number | null;
}

export type ImageState = 'processing' | 'ready' | 'failed';

export interface ImageInfo {
  readonly id: string;
  readonly status: ImageState;
  readonly failureReason: string | null;
  /** `#RRGGBB` once ready. */
  readonly accent: string | null;
  /** Variant URLs by edge in px (`64`, `256`, `1024`), when the server lists them. */
  readonly urls: ReadonlyMap<number, string>;
}

export interface Submitted {
  readonly imageId: string;
  readonly status: ImageState;
}

/** What the island needs from the server. Fakes implement it in tests and in fixture mode. */
export interface MediaApi {
  createUpload(contentType: string, sizeBytes: number): Promise<UploadSlot>;
  completeUpload(uploadId: string, crop: Crop): Promise<Submitted>;
  image(imageId: string): Promise<ImageInfo>;
  recrop(imageId: string, crop: Crop): Promise<Submitted>;
}

const IMAGE_STATES: readonly ImageState[] = ['processing', 'ready', 'failed'];

function obj(v: unknown, what: string): Record<string, unknown> {
  if (typeof v !== 'object' || v === null || Array.isArray(v)) {
    throw new DocumentError(`${what}: not an object.`);
  }
  return v as Record<string, unknown>;
}

function nonEmpty(v: unknown, what: string): string {
  if (typeof v !== 'string' || v === '') throw new DocumentError(`${what} is missing.`);
  return v;
}

function state(v: unknown, what: string): ImageState {
  if (typeof v === 'string' && (IMAGE_STATES as readonly string[]).includes(v)) {
    return v as ImageState;
  }
  throw new DocumentError(`${what}: unknown status ${String(v)}.`);
}

export function parseUploadSlot(json: unknown): UploadSlot {
  const o = obj(json, 'upload slot');
  const putUrl = nonEmpty(o.put_url, 'put_url');
  try {
    const u = new URL(putUrl);
    if (u.protocol !== 'https:' && u.protocol !== 'http:') throw new Error(u.protocol);
  } catch {
    throw new DocumentError('put_url is not an http(s) URL.');
  }
  const headers: Record<string, string> = {};
  if (o.headers !== undefined && o.headers !== null) {
    for (const [k, v] of Object.entries(obj(o.headers, 'headers'))) {
      if (typeof v === 'string') headers[k] = v;
    }
  }
  const expires = typeof o.expires_at === 'string' ? Date.parse(o.expires_at) : NaN;
  return {
    uploadId: nonEmpty(o.upload_id, 'upload_id'),
    putUrl,
    headers,
    expiresAt: Number.isFinite(expires) ? expires : null,
  };
}

export function parseSubmitted(json: unknown): Submitted {
  const o = obj(json, 'image');
  return {
    imageId: nonEmpty(o.image_id, 'image_id'),
    status: o.status === undefined ? 'processing' : state(o.status, 'image'),
  };
}

/**
 * `urls` is read as an object keyed by variant edge (`{"64": "https://…/64.webp", …}`); entries
 * that are not safe media URLs are dropped.
 */
export function parseImageInfo(id: string, json: unknown): ImageInfo {
  const o = obj(json, 'image');
  const urls = new Map<number, string>();
  if (typeof o.urls === 'object' && o.urls !== null && !Array.isArray(o.urls)) {
    for (const [k, v] of Object.entries(o.urls as Record<string, unknown>)) {
      const px = Number(k);
      const url = safeMediaUrl(v);
      if (Number.isSafeInteger(px) && px > 0 && url) urls.set(px, url);
    }
  }
  return {
    id,
    status: state(o.status, 'image'),
    failureReason:
      typeof o.failure_reason === 'string' && o.failure_reason !== '' ? o.failure_reason : null,
    accent: safeColour(o.accent_color),
    urls,
  };
}

/** Integer crop body (`{x, y, size}`). */
function cropBody(crop: Crop): { crop: Crop } {
  return { crop: { x: Math.round(crop.x), y: Math.round(crop.y), size: Math.round(crop.size) } };
}

const seg = (id: string): string => encodeURIComponent(id);

/** The real endpoints, through the shell's `ApiClient` (session cookie, CSRF header). */
export function httpMediaApi(api: Pick<ApiClient, 'data'>): MediaApi {
  return {
    async createUpload(contentType, sizeBytes) {
      return parseUploadSlot(
        await api.data('POST', '/v1/media/uploads', {
          content_type: contentType,
          size_bytes: sizeBytes,
        }),
      );
    },
    async completeUpload(uploadId, crop) {
      return parseSubmitted(
        await api.data('POST', `/v1/media/uploads/${seg(uploadId)}/complete`, cropBody(crop)),
      );
    },
    async image(imageId) {
      return parseImageInfo(imageId, await api.data('GET', `/v1/media/images/${seg(imageId)}`));
    },
    async recrop(imageId, crop) {
      return parseSubmitted(
        await api.data('POST', `/v1/media/images/${seg(imageId)}/recrop`, cropBody(crop)),
      );
    },
  };
}

/**
 * The best URL to show an image at `px` device pixels: the smallest listed variant at least that
 * large (else the largest), or — when the server lists none — the published variant key
 * `i/{image_id}/{size}.webp` on the CDN (docs/08 §1), sized from `/v1/config` `variant_sizes_px`.
 */
export function imageUrl(
  info: Pick<ImageInfo, 'id' | 'urls'>,
  px: number,
  cdnBaseUrl: string,
  variantSizes: readonly number[],
): string | null {
  const pick = (sizes: number[]): number | undefined =>
    sizes.sort((a, b) => a - b).find((s) => s >= px) ?? sizes.at(-1);
  const listed = pick([...info.urls.keys()]);
  if (listed !== undefined) return info.urls.get(listed) ?? null;
  const size = pick([...variantSizes]);
  if (size === undefined) return null;
  return safeMediaUrl(`${cdnBaseUrl}/i/${seg(info.id)}/${size}.webp`);
}
