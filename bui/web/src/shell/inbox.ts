/**
 * The bell's unread count (messaging/docs/messaging.md §8). Messaging's inbox is mounted in an app by the
 * gateway (`messaging_inbox`), so the count is the app's own `GET <api>/v1/inbox/unread`:
 * `{"unread": n, "poll_secs": s}`, revalidated with its `ETag`.
 *
 * - The count is asked for at start, whenever the page becomes visible again, after `refresh()` (the
 *   shell calls it when screens change), and every `poll_secs` while the page is visible.
 * - `404` means the app has no inbox mount (messaging not deployed there): the poller stops for good
 *   and the bell is hidden. Other failures keep the last count and try again on the next tick.
 */
import { useCallback, useEffect, useRef, useState } from 'react';

/** Until the server says otherwise (`poll_secs`, from messaging's `[limits]`). */
const FIRST_POLL_SECS = 60;

export interface InboxOptions {
  /** The shell route the bell opens (default `/inbox`). */
  readonly route?: string;
}

/** What the bell shows: nothing yet / no inbox (`null`), or the count. */
export type Unread = number | null;

export interface UnreadPollerOptions {
  /** The app's API through the gateway, e.g. `/finexito/api`. */
  readonly apiBaseUrl: string;
  readonly clientId: string;
  readonly fetchFn: typeof fetch;
  readonly onChange: (unread: Unread) => void;
}

/** Framework-free so that shells that are not React components (Baldosa's controller) can use it. */
export class UnreadPoller {
  private etag: string | null = null;
  private unread: Unread = null;
  private pollSecs = FIRST_POLL_SECS;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private inFlight = false;
  private gone = false;
  private running = false;
  private readonly url: string;

  constructor(private readonly opts: UnreadPollerOptions) {
    this.url = `${opts.apiBaseUrl.replace(/\/+$/, '')}/v1/inbox/unread`;
  }

  start(): void {
    if (this.running || this.gone) return;
    this.running = true;
    document.addEventListener('visibilitychange', this.onVisibility);
    void this.refresh();
  }

  stop(): void {
    this.running = false;
    document.removeEventListener('visibilitychange', this.onVisibility);
    this.clearTimer();
  }

  /** Asks now (cheap: a `304` when nothing changed). */
  async refresh(): Promise<void> {
    if (!this.running || this.gone || this.inFlight) return;
    this.inFlight = true;
    this.clearTimer();
    try {
      const res = await this.opts.fetchFn(this.url, {
        credentials: 'include',
        headers: {
          Accept: 'application/json',
          'Baldosa-Client': this.opts.clientId,
          ...(this.etag ? { 'If-None-Match': this.etag } : {}),
        },
      });
      if (res.status === 404) {
        this.gone = true;
        this.stop();
        this.set(null);
        return;
      }
      if (res.ok) {
        const body = (await res.json()) as { unread?: unknown; poll_secs?: unknown };
        if (typeof body.poll_secs === 'number' && body.poll_secs > 0) {
          this.pollSecs = body.poll_secs;
        }
        if (typeof body.unread === 'number' && body.unread >= 0) {
          this.etag = res.headers.get('ETag');
          this.set(Math.floor(body.unread));
        }
      }
      // 304: unchanged. 401 and the rest: keep what is shown, ask again on the next tick.
    } catch {
      // Offline: the same.
    } finally {
      this.inFlight = false;
      this.schedule();
    }
  }

  private set(unread: Unread): void {
    if (unread === this.unread) return;
    this.unread = unread;
    this.opts.onChange(unread);
  }

  private schedule(): void {
    this.clearTimer();
    if (!this.running || this.gone || document.visibilityState === 'hidden') return;
    this.timer = setTimeout(() => void this.refresh(), this.pollSecs * 1000);
  }

  private clearTimer(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private readonly onVisibility = (): void => {
    if (document.visibilityState === 'hidden') this.clearTimer();
    else void this.refresh();
  };
}

/** The unread count for a signed-in person (`enabled`), and a function to ask again now. */
export function useUnread(
  opts: Omit<UnreadPollerOptions, 'onChange'> & { readonly enabled: boolean },
): { unread: Unread; refresh: () => void } {
  const [unread, setUnread] = useState<Unread>(null);
  const poller = useRef<UnreadPoller | null>(null);
  const { apiBaseUrl, clientId, fetchFn, enabled } = opts;
  useEffect(() => {
    if (!enabled) return;
    const p = new UnreadPoller({ apiBaseUrl, clientId, fetchFn, onChange: setUnread });
    poller.current = p;
    p.start();
    return () => {
      p.stop();
      poller.current = null;
      setUnread(null);
    };
  }, [apiBaseUrl, clientId, fetchFn, enabled]);
  const refresh = useCallback(() => {
    void poller.current?.refresh();
  }, []);
  return { unread, refresh };
}

/** The badge text: `9+` above nine. */
export function unreadLabel(n: number): string {
  return n > 9 ? '9+' : String(n);
}
