/**
 * Tells the stats service what happened in an app (stats/docs/stats.md §2). Events wait here and go out in the
 * background: ten at once, or whatever there is after ten seconds, or when the page goes away. Nobody waits for
 * them, and nothing in them says who it was.
 */
import { randomId } from './api';

/** The gateway's address of the stats API, the same for every app. */
export const STATS_URL = '/stats/api/v1/events';
export const BATCH = 10;
export const EVERY_MS = 10_000;
/** While the server is away the tries get rarer, up to this. */
export const AWAY_MAX_MS = 5 * 60_000;
/** More than this is not kept while there is no connection: the oldest go. */
export const KEPT = 50;
const ONCE_KEY = 'baldosa.stats.once';

export interface StatsDeps {
  readonly fetchFn: typeof fetch;
  readonly url?: string;
  /** Remembers what was counted for as long as the tab is open, also across the trip to the sign-in page. */
  readonly storage?: Pick<Storage, 'getItem' | 'setItem'> | null;
}

interface Event {
  readonly id: string;
  readonly type: string;
  readonly [field: string]: string;
}

export class Stats {
  private queue: Event[] = [];
  private timer: ReturnType<typeof setTimeout> | null = null;
  private sending = false;
  private away = 0;
  private disposed = false;
  private readonly counted: Set<string>;

  constructor(private readonly deps: StatsDeps) {
    this.counted = this.remembered();
    document.addEventListener('visibilitychange', this.handleHidden);
    window.addEventListener('pagehide', this.handleHidden);
  }

  dispose(): void {
    this.disposed = true;
    document.removeEventListener('visibilitychange', this.handleHidden);
    window.removeEventListener('pagehide', this.handleHidden);
    void this.flush(true);
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  record(type: string, fields: Readonly<Record<string, string>> = {}): void {
    this.queue.push({ ...fields, id: randomId(), type });
    this.queue = this.queue.slice(-KEPT);
    if (this.queue.length >= BATCH && this.away === 0) void this.flush();
    else this.wait();
  }

  /** The same event with the same fields counts once in a visit. */
  recordOnce(type: string, fields: Readonly<Record<string, string>> = {}): void {
    const what = JSON.stringify([type, fields]);
    if (this.counted.has(what)) return;
    this.counted.add(what);
    try {
      this.deps.storage?.setItem(ONCE_KEY, JSON.stringify([...this.counted]));
    } catch {
      // Storage is blocked or full: the page remembers.
    }
    this.record(type, fields);
  }

  /** Sends what there is. `leaving`: the page is going away, so the browser has to finish it alone. */
  async flush(leaving = false): Promise<void> {
    if (this.queue.length === 0 || (this.sending && !leaving)) return;
    const events = this.queue;
    this.queue = [];
    this.sending = true;
    try {
      const res = await this.deps.fetchFn(this.deps.url ?? STATS_URL, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ events }),
        keepalive: leaving,
      });
      // The server is away: later. A refusal would only come again.
      if (res.status >= 500 || res.status === 429) this.keep(events);
      else this.away = 0;
    } catch {
      this.keep(events);
    } finally {
      this.sending = false;
    }
    if (this.queue.length > 0) this.wait();
  }

  /** Each has its id, so one that did arrive is not counted twice. */
  private keep(events: Event[]): void {
    this.queue = [...events, ...this.queue].slice(-KEPT);
    this.away += 1;
  }

  private wait(): void {
    if (this.disposed) return;
    const after = Math.min(EVERY_MS * 2 ** this.away, AWAY_MAX_MS);
    this.timer ??= setTimeout(() => {
      this.timer = null;
      void this.flush();
    }, after);
  }

  private readonly handleHidden = (event: globalThis.Event): void => {
    if (event.type === 'pagehide' || document.visibilityState === 'hidden') void this.flush(true);
  };

  private remembered(): Set<string> {
    try {
      const seen: unknown = JSON.parse(this.deps.storage?.getItem(ONCE_KEY) ?? '[]');
      return new Set(Array.isArray(seen) ? seen.filter((s) => typeof s === 'string') : []);
    } catch {
      return new Set();
    }
  }
}
