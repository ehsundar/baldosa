/**
 * One picture on its way to `ready` (media/docs/media-pipeline.md §2): the upload state machine.
 *
 * ```
 * upload:  requesting → uploading (progress) → completing → processing → ready
 * re-crop:                                     completing → processing → ready
 *                    any step ─ error ─→ failed (retryable or not) ─ retry ─→ resumes that step
 *                    any step ─ cancel ─→ cancelled
 * ```
 *
 * Retrying resumes where it failed: a slot that is still valid is reused, bytes that reached the
 * bucket are not sent again, and a slot that expired (15 min) or was refused is replaced by a new
 * one. Processing is polled every 500 ms for up to 30 s (docs/08 §2); after that the job stays in
 * `processing` with `slow` set, and {@link ImageJob.checkAgain} polls once more. The image id is
 * known from `completing` on, so a still-processing picture can already be saved with the listing.
 */
import { DocumentError, HttpError } from '../../api';
import type { Crop } from './crop';
import type { ImageInfo, MediaApi, UploadSlot } from './api';
import { PutError, type PutFn } from './put';

/** Poll interval while an image is processing (docs/08 §2 sequence: every 500 ms). */
export const POLL_INTERVAL_MS = 500;
/** How long to poll before reporting "taking longer than usual" (docs/08 §2: up to 30 s). */
export const POLL_TIMEOUT_MS = 30_000;
/** A slot this close to its expiry is replaced rather than used (a large `PUT` takes a while). */
export const SLOT_EXPIRY_MARGIN_MS = 60_000;

export type JobPhase =
  'requesting' | 'uploading' | 'completing' | 'processing' | 'ready' | 'failed' | 'cancelled';

export interface JobState {
  readonly phase: JobPhase;
  /** Bytes sent so far / total (uploading). */
  readonly loaded: number;
  readonly total: number;
  /** Known from `completing` on. */
  readonly imageId: string | null;
  /** The server's view once ready (or failed while processing). */
  readonly info: ImageInfo | null;
  readonly error: string | null;
  /** Whether {@link ImageJob.retry} can help. */
  readonly retryable: boolean;
  /** Still processing after the poll window. */
  readonly slow: boolean;
}

export type JobSource =
  | { readonly kind: 'upload'; readonly blob: Blob; readonly contentType: string }
  | { readonly kind: 'recrop'; readonly imageId: string }
  /** An image the form already had (`value`): only its status is polled. */
  | { readonly kind: 'existing'; readonly imageId: string };

export interface JobDeps {
  readonly api: MediaApi;
  readonly put: PutFn;
  readonly now?: () => number;
  readonly sleep?: (ms: number, signal: AbortSignal) => Promise<void>;
  readonly pollIntervalMs?: number;
  readonly pollTimeoutMs?: number;
}

export const NETWORK_MESSAGE = 'Check your connection and try again.';
export const RATE_LIMITED_MESSAGE =
  'Too many uploads right now. Please wait a moment and try again.';
export const SIGNED_OUT_MESSAGE = 'Your session has ended. Sign in again to upload.';
export const SERVER_MESSAGE = 'Something went wrong. Please try again.';
export const PROCESSING_FAILED = 'This picture could not be processed.';

/** Waits `ms`, rejecting with an `AbortError` when `signal` aborts. */
export function abortableSleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new DOMException('Cancelled.', 'AbortError'));
      return;
    }
    const t = setTimeout(() => {
      signal.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    const onAbort = (): void => {
      clearTimeout(t);
      reject(new DOMException('Cancelled.', 'AbortError'));
    };
    signal.addEventListener('abort', onAbort, { once: true });
  });
}

const isAbort = (err: unknown): boolean => err instanceof DOMException && err.name === 'AbortError';

/** A user-facing message and whether retrying may help. */
export function describeError(err: unknown): { message: string; retryable: boolean } {
  if (err instanceof PutError) {
    return { message: err.status === 0 ? NETWORK_MESSAGE : SERVER_MESSAGE, retryable: true };
  }
  if (err instanceof HttpError) {
    if (err.status === 401) return { message: SIGNED_OUT_MESSAGE, retryable: false };
    if (err.status === 429) return { message: RATE_LIMITED_MESSAGE, retryable: true };
    if (err.status >= 500 || err.status === 408)
      return { message: SERVER_MESSAGE, retryable: true };
    // 4xx: the server names the cap or problem ("Up to 20 uploads at a time", "Crop is too small").
    return { message: err.serverMessage ?? SERVER_MESSAGE, retryable: false };
  }
  if (err instanceof DocumentError) return { message: SERVER_MESSAGE, retryable: true };
  return { message: NETWORK_MESSAGE, retryable: true };
}

const INITIAL: JobState = {
  phase: 'requesting',
  loaded: 0,
  total: 0,
  imageId: null,
  info: null,
  error: null,
  retryable: false,
  slow: false,
};

export class ImageJob {
  private current: JobState;
  private slot: UploadSlot | null = null;
  private uploaded = false;
  private abort: AbortController | null = null;
  private running: Promise<void> | null = null;
  private cause: unknown = null;

  constructor(
    readonly source: JobSource,
    readonly crop: Crop,
    private readonly deps: JobDeps,
    private readonly onChange: (state: JobState) => void = () => undefined,
  ) {
    this.current = {
      ...INITIAL,
      phase:
        source.kind === 'upload'
          ? 'requesting'
          : source.kind === 'recrop'
            ? 'completing'
            : 'processing',
      total: source.kind === 'upload' ? source.blob.size : 0,
      imageId: source.kind === 'existing' ? source.imageId : null,
    };
  }

  get state(): JobState {
    return this.current;
  }

  /** What went wrong in the last run; `null` when it did not, or the server could not process the picture. */
  get failure(): unknown {
    return this.cause;
  }

  /** Whether the job is between steps that need the network (not ready, failed or cancelled). */
  get active(): boolean {
    return this.running !== null;
  }

  /** Starts the job, or resumes it after a failure (`retry`) or a slow poll (`checkAgain`). */
  run(): Promise<void> {
    if (this.current.phase === 'cancelled') return Promise.resolve();
    this.running ??= this.steps().finally(() => {
      this.running = null;
    });
    return this.running;
  }

  retry(): Promise<void> {
    if (this.current.phase !== 'failed' || !this.current.retryable) return Promise.resolve();
    return this.run();
  }

  checkAgain(): Promise<void> {
    if (this.current.phase !== 'processing' || !this.current.slow) return Promise.resolve();
    return this.run();
  }

  cancel(): void {
    this.abort?.abort();
    if (this.running === null && this.current.phase !== 'ready') {
      this.set({ phase: 'cancelled', error: null, retryable: false });
    }
  }

  private set(patch: Partial<JobState>): void {
    this.current = { ...this.current, ...patch };
    this.onChange(this.current);
  }

  private fail(err: unknown, retryable?: boolean): void {
    this.cause = err;
    const d = describeError(err);
    this.set({
      phase: 'failed',
      error: d.message,
      retryable: retryable ?? d.retryable,
      slow: false,
    });
  }

  private now(): number {
    return (this.deps.now ?? Date.now)();
  }

  private slotUsable(): boolean {
    const s = this.slot;
    if (!s) return false;
    return s.expiresAt === null || s.expiresAt - this.now() > SLOT_EXPIRY_MARGIN_MS;
  }

  private async steps(): Promise<void> {
    this.cause = null;
    const abort = new AbortController();
    this.abort = abort;
    const { signal } = abort;
    const { api } = this.deps;
    try {
      if (this.current.imageId === null) {
        if (this.source.kind === 'upload') {
          const { blob, contentType } = this.source;
          if (!this.uploaded || !this.slotUsable()) {
            if (!this.slotUsable()) {
              this.set({ phase: 'requesting', error: null, retryable: false, slow: false });
              this.slot = await api.createUpload(contentType, blob.size);
              this.uploaded = false;
              if (signal.aborted) throw new DOMException('Cancelled.', 'AbortError');
            }
            const slot = this.slot;
            if (!slot) throw new DocumentError('No upload slot.');
            this.set({ phase: 'uploading', loaded: 0, total: blob.size, error: null });
            try {
              await this.deps.put({
                url: slot.putUrl,
                headers: slot.headers,
                body: blob,
                signal,
                onProgress: (loaded, total) => {
                  this.set({ loaded, total });
                },
              });
            } catch (err) {
              // A refused signature (expired or mismatched) needs a fresh slot on retry.
              if (err instanceof PutError && (err.status === 400 || err.status === 403)) {
                this.slot = null;
              }
              throw err;
            }
            this.uploaded = true;
          }
          const slot = this.slot;
          if (!slot) throw new DocumentError('No upload slot.');
          this.set({ phase: 'completing', loaded: blob.size, error: null, retryable: false });
          try {
            const done = await api.completeUpload(slot.uploadId, this.crop);
            this.set({ imageId: done.imageId });
          } catch (err) {
            // Unknown or expired slot (the bucket lifecycle removed the bytes): start over.
            if (err instanceof HttpError && (err.status === 404 || err.status === 410)) {
              this.slot = null;
              this.uploaded = false;
              this.fail(err, true);
              return;
            }
            throw err;
          }
        } else if (this.source.kind === 'recrop') {
          this.set({ phase: 'completing', error: null, retryable: false });
          const done = await api.recrop(this.source.imageId, this.crop);
          this.set({ imageId: done.imageId });
        }
      }
      if (signal.aborted) throw new DOMException('Cancelled.', 'AbortError');
      await this.poll(signal);
    } catch (err) {
      if (isAbort(err) || signal.aborted) {
        this.set({ phase: 'cancelled', error: null, retryable: false });
        return;
      }
      this.fail(err);
    } finally {
      if (this.abort === abort) this.abort = null;
    }
  }

  private async poll(signal: AbortSignal): Promise<void> {
    const id = this.current.imageId;
    if (id === null) throw new DocumentError('No image id.');
    this.set({ phase: 'processing', error: null, retryable: false, slow: false });
    const interval = this.deps.pollIntervalMs ?? POLL_INTERVAL_MS;
    const timeout = this.deps.pollTimeoutMs ?? POLL_TIMEOUT_MS;
    const sleep = this.deps.sleep ?? abortableSleep;
    const end = this.now() + timeout;
    for (;;) {
      let info: ImageInfo | null = null;
      try {
        info = await this.deps.api.image(id);
      } catch (err) {
        // A missing image will not appear; anything else may be a blip, so keep polling.
        if (err instanceof HttpError && (err.status === 404 || err.status === 401)) throw err;
      }
      if (signal.aborted) throw new DOMException('Cancelled.', 'AbortError');
      if (info?.status === 'ready') {
        this.set({ phase: 'ready', info, error: null, retryable: false, slow: false });
        return;
      }
      if (info?.status === 'failed') {
        this.set({
          phase: 'failed',
          info,
          error: info.failureReason ?? PROCESSING_FAILED,
          retryable: false,
          slow: false,
        });
        return;
      }
      if (this.now() >= end) {
        this.set({ slow: true });
        return;
      }
      await sleep(interval, signal);
    }
  }
}
