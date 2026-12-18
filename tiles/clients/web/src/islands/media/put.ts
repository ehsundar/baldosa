/**
 * The direct `PUT` of an original to its presigned URL (media/docs/media-pipeline.md §2, ADR-0012).
 * `XMLHttpRequest` rather than `fetch`, because only XHR reports upload progress. The request carries
 * exactly the headers the upload slot named (a presigned URL may sign them) and no credentials.
 */

export interface PutRequest {
  readonly url: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly body: Blob;
  readonly onProgress?: (loaded: number, total: number) => void;
  readonly signal?: AbortSignal;
}

export type PutFn = (req: PutRequest) => Promise<void>;

/** A failed `PUT`: `status` 0 = network error / no response. */
export class PutError extends Error {
  constructor(readonly status: number) {
    super(status === 0 ? 'The upload did not reach the server.' : `Upload failed (${status}).`);
    this.name = 'PutError';
  }
}

/** Headers browsers set themselves and refuse from scripts (they would throw or be ignored). */
const FORBIDDEN_HEADERS = new Set(['content-length', 'host', 'connection', 'expect']);

/** The subset of `XMLHttpRequest` used here (so tests can supply a fake). */
export interface XhrLike {
  open(method: string, url: string): void;
  setRequestHeader(name: string, value: string): void;
  send(body: Blob): void;
  abort(): void;
  readonly status: number;
  withCredentials: boolean;
  onload: (() => void) | null;
  onerror: (() => void) | null;
  onabort: (() => void) | null;
  ontimeout: (() => void) | null;
  readonly upload: {
    onprogress: ((e: { loaded: number; total: number; lengthComputable: boolean }) => void) | null;
  };
}

/** A `PutFn` over `XMLHttpRequest` (or `makeXhr` in tests). */
export function xhrPut(
  makeXhr: () => XhrLike = () => new XMLHttpRequest() as unknown as XhrLike,
): PutFn {
  return (req) =>
    new Promise<void>((resolve, reject) => {
      if (req.signal?.aborted) {
        reject(new DOMException('Upload cancelled.', 'AbortError'));
        return;
      }
      const xhr = makeXhr();
      const onAbort = (): void => {
        xhr.abort();
      };
      const done = (): void => req.signal?.removeEventListener('abort', onAbort);
      xhr.open('PUT', req.url);
      xhr.withCredentials = false;
      for (const [name, value] of Object.entries(req.headers)) {
        if (!FORBIDDEN_HEADERS.has(name.toLowerCase())) xhr.setRequestHeader(name, value);
      }
      xhr.upload.onprogress = (e) => {
        req.onProgress?.(e.loaded, e.lengthComputable ? e.total : req.body.size);
      };
      xhr.onload = () => {
        done();
        if (xhr.status >= 200 && xhr.status < 300) {
          req.onProgress?.(req.body.size, req.body.size);
          resolve();
        } else {
          reject(new PutError(xhr.status));
        }
      };
      xhr.onerror = () => {
        done();
        reject(new PutError(0));
      };
      xhr.ontimeout = xhr.onerror;
      xhr.onabort = () => {
        done();
        reject(new DOMException('Upload cancelled.', 'AbortError'));
      };
      req.signal?.addEventListener('abort', onAbort, { once: true });
      xhr.send(req.body);
    });
}
