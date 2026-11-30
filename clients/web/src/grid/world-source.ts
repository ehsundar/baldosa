/**
 * Reads `world.json` from the public bucket (never the API, ADR-0011) and keeps it fresh: on start,
 * whenever the page regains focus or becomes visible, and every `pollMs` (decision log: focus + 60 s).
 */
import { parseWorldDoc, type WorldDoc } from './docs';

/** Poll interval for `world.json` (docs/decision-log.md, 2026-11-30). */
export const WORLD_POLL_MS = 60_000;

export interface WorldSourceOptions {
  readonly fetchFn: typeof fetch;
  readonly cdnBaseUrl: string;
  /** Called with every new or changed document. */
  readonly onWorld: (doc: WorldDoc) => void;
  readonly onError: (err: unknown) => void;
  readonly pollMs?: number;
  /** Event source for focus / visibility; defaults to `window` and `document`. */
  readonly win?: Pick<Window, 'addEventListener' | 'removeEventListener'> | null;
  readonly doc?: Pick<
    Document,
    'addEventListener' | 'removeEventListener' | 'visibilityState'
  > | null;
}

export class WorldSource {
  private timer: ReturnType<typeof setInterval> | null = null;
  private inFlight: Promise<void> | null = null;
  private lastText: string | null = null;
  private readonly win: WorldSourceOptions['win'];
  private readonly doc: WorldSourceOptions['doc'];

  constructor(private readonly opts: WorldSourceOptions) {
    this.win = opts.win === undefined ? globalThis.window : opts.win;
    this.doc = opts.doc === undefined ? globalThis.document : opts.doc;
  }

  get url(): string {
    return `${this.opts.cdnBaseUrl}/world.json`;
  }

  start(): Promise<void> {
    this.stop();
    this.win?.addEventListener('focus', this.handleWake);
    this.doc?.addEventListener('visibilitychange', this.handleWake);
    this.timer = setInterval(() => void this.refresh(), this.opts.pollMs ?? WORLD_POLL_MS);
    return this.refresh();
  }

  stop(): void {
    if (this.timer !== null) clearInterval(this.timer);
    this.timer = null;
    this.win?.removeEventListener('focus', this.handleWake);
    this.doc?.removeEventListener('visibilitychange', this.handleWake);
  }

  /** Fetches once; concurrent calls share one request. Errors go to `onError`. */
  refresh(): Promise<void> {
    this.inFlight ??= this.fetchOnce().finally(() => {
      this.inFlight = null;
    });
    return this.inFlight;
  }

  private async fetchOnce(): Promise<void> {
    try {
      // `no-cache` revalidates with the CDN (10 s max-age) instead of trusting the browser cache.
      const res = await this.opts.fetchFn(this.url, { cache: 'no-cache' });
      if (!res.ok) throw new Error(`GET world.json failed with ${res.status}.`);
      const text = await res.text();
      if (text === this.lastText) return;
      const doc = parseWorldDoc(JSON.parse(text));
      this.lastText = text;
      this.opts.onWorld(doc);
    } catch (err) {
      this.opts.onError(err);
    }
  }

  private readonly handleWake = (): void => {
    if (this.doc?.visibilityState === 'hidden') return;
    void this.refresh();
  };
}
