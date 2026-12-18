/**
 * Image request budget (tiles/docs/grid-and-rendering.md §6): at most N concurrent requests, nearest the
 * viewport centre first; requests for tiles that are no longer wanted are aborted. Images are decoded
 * off the main thread (`createImageBitmap`) and handed to the renderer, which uploads them to an
 * atlas slot.
 */

/** Concurrent image requests (§6: "≈ 6–8"). */
export const IMAGE_MAX_CONCURRENT = 6;
/** Wait before retrying an image that failed to load or decode. */
export const IMAGE_RETRY_MS = 30_000;

export interface ImageRequest {
  /** Cache key, `{image_id}/{level}`. */
  readonly key: string;
  readonly url: string;
  /** Atlas slot edge in px; the decoded image is resized to it. */
  readonly px: number;
}

export type Decoder<T> = (blob: Blob, px: number) => Promise<T>;

/** Decodes and resizes off the main thread. */
export const decodeImageBitmap: Decoder<ImageBitmap> = (blob, px) =>
  createImageBitmap(blob, {
    resizeWidth: px,
    resizeHeight: px,
    resizeQuality: 'high',
    premultiplyAlpha: 'none',
    colorSpaceConversion: 'default',
  });

export interface ImageLoaderOptions<T> {
  readonly fetchFn: typeof fetch;
  readonly decode: Decoder<T>;
  readonly onLoaded: (key: string, image: T) => void;
  /** Whether `key` is already available (cached in an atlas); such requests are skipped. */
  readonly isCached: (key: string) => boolean;
  readonly maxConcurrent?: number;
  readonly retryMs?: number;
  readonly now?: () => number;
}

export class ImageLoader<T> {
  private readonly inFlight = new Map<string, AbortController>();
  private readonly failedAt = new Map<string, number>();
  private queue: ImageRequest[] = [];
  private wanted = new Set<string>();

  constructor(private readonly opts: ImageLoaderOptions<T>) {}

  get activeCount(): number {
    return this.inFlight.size;
  }

  get queuedCount(): number {
    return this.queue.length;
  }

  /**
   * Replaces the wanted set with `requests`, in priority order (nearest first). In-flight requests
   * that are no longer wanted are aborted.
   */
  setWanted(requests: readonly ImageRequest[]): void {
    const now = (this.opts.now ?? Date.now)();
    const retryMs = this.opts.retryMs ?? IMAGE_RETRY_MS;
    this.wanted = new Set(requests.map((r) => r.key));
    for (const [key, controller] of this.inFlight) {
      if (!this.wanted.has(key)) {
        controller.abort();
        this.inFlight.delete(key);
      }
    }
    this.queue = requests.filter((r) => {
      if (this.inFlight.has(r.key) || this.opts.isCached(r.key)) return false;
      const failed = this.failedAt.get(r.key);
      return failed === undefined || now - failed >= retryMs;
    });
    this.pump();
  }

  /** Aborts everything (e.g. on context loss or teardown). */
  cancelAll(): void {
    for (const controller of this.inFlight.values()) controller.abort();
    this.inFlight.clear();
    this.queue = [];
    this.wanted.clear();
  }

  private pump(): void {
    const max = this.opts.maxConcurrent ?? IMAGE_MAX_CONCURRENT;
    while (this.inFlight.size < max && this.queue.length > 0) {
      const req = this.queue.shift();
      if (!req) break;
      if (this.inFlight.has(req.key) || this.opts.isCached(req.key)) continue;
      const controller = new AbortController();
      this.inFlight.set(req.key, controller);
      void this.load(req, controller);
    }
  }

  private async load(req: ImageRequest, controller: AbortController): Promise<void> {
    try {
      const res = await this.opts.fetchFn(req.url, { signal: controller.signal });
      if (!res.ok) throw new Error(`GET ${req.url} failed with ${res.status}.`);
      const aborted = (): boolean => controller.signal.aborted;
      const blob = await res.blob();
      if (aborted()) return;
      const image = await this.opts.decode(blob, req.px);
      if (aborted()) {
        (image as { close?: () => void }).close?.();
        return;
      }
      this.opts.onLoaded(req.key, image);
    } catch {
      if (!controller.signal.aborted) this.failedAt.set(req.key, (this.opts.now ?? Date.now)());
    } finally {
      if (this.inFlight.get(req.key) === controller) this.inFlight.delete(req.key);
      this.pump();
    }
  }
}
