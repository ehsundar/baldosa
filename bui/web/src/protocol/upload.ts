/**
 * Uploading a picture through an app's media API (media/docs/media-pipeline.md): ask for a slot, `PUT` the
 * file straight to storage, say it is there, and wait until it is ready. The picture keeps its own shape.
 */
import { isObject } from './types';

/** `fetch` within the app's API, as the signed-in person; the path starts with `/v1/`. */
export type ApiRequest = (
  path: string,
  init?: { method?: 'GET' | 'POST'; body?: unknown },
) => Promise<Response>;

export interface UploadOptions {
  /** Sends the file to storage; not the app's API, so without the person's token. */
  readonly put?: typeof fetch;
  readonly pollMs?: number;
  readonly timeoutMs?: number;
}

const FAILED = 'The picture could not be uploaded. Please try again.';

async function answer(res: Response): Promise<Record<string, unknown>> {
  const body: unknown = await res.json().catch(() => null);
  if (!res.ok) {
    const error = isObject(body) && isObject(body.error) ? body.error : null;
    throw new Error(typeof error?.message === 'string' ? error.message : FAILED);
  }
  if (!isObject(body)) throw new Error(FAILED);
  return body;
}

/** Uploads `file` through `endpoint` and answers with the address of its largest picture. */
export async function uploadPicture(
  request: ApiRequest,
  endpoint: string,
  file: File,
  { put = fetch, pollMs = 700, timeoutMs = 120_000 }: UploadOptions = {},
): Promise<string> {
  if (!endpoint.startsWith('/v1/') || endpoint.includes('..')) throw new Error(FAILED);
  const slot = await answer(
    await request(`${endpoint}/uploads`, {
      method: 'POST',
      body: { content_type: file.type, size_bytes: file.size },
    }),
  );
  const { upload_id: upload, put_url: url } = slot;
  if (typeof upload !== 'string' || typeof url !== 'string') throw new Error(FAILED);
  const headers = isObject(slot.headers) ? (slot.headers as Record<string, string>) : {};
  const sent = await put(url, { method: 'PUT', headers, body: file });
  if (!sent.ok) throw new Error(FAILED);

  const done = await answer(
    await request(`${endpoint}/uploads/${upload}/complete`, {
      method: 'POST',
      body: { shape: 'original' },
    }),
  );
  const image = done.image_id;
  if (typeof image !== 'string') throw new Error(FAILED);
  const until = Date.now() + timeoutMs;
  for (;;) {
    const now = await answer(await request(`${endpoint}/images/${image}`));
    if (now.status === 'failed')
      throw new Error(typeof now.failure_reason === 'string' ? now.failure_reason : FAILED);
    if (now.status === 'ready' && isObject(now.urls)) {
      const largest = Object.entries(now.urls)
        .filter((e): e is [string, string] => typeof e[1] === 'string')
        .sort((a, b) => Number(b[0]) - Number(a[0]))[0];
      if (!largest) throw new Error(FAILED);
      return largest[1];
    }
    if (Date.now() > until) throw new Error('The picture is taking too long. Please try again.');
    await new Promise((r) => setTimeout(r, pollMs));
  }
}
