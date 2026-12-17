import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { UnreadPoller, unreadLabel, type Unread } from './inbox';

function json(body: unknown, etag: string | null = null, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...(etag ? { ETag: etag } : {}) },
  });
}

function setup(replies: (() => Response | Promise<Response>)[]) {
  const seen: Unread[] = [];
  const requests: RequestInit[] = [];
  const urls: string[] = [];
  const fetchFn = vi.fn((url: string, init?: RequestInit) => {
    urls.push(url);
    requests.push(init ?? {});
    const next = replies.shift();
    if (!next) throw new Error('no more replies');
    return Promise.resolve(next());
  });
  const poller = new UnreadPoller({
    apiBaseUrl: '/finexito/api/',
    clientId: 'web/1.0.0',
    fetchFn: fetchFn as unknown as typeof fetch,
    onChange: (u) => seen.push(u),
  });
  return { poller, seen, requests, urls, fetchFn };
}

const flush = () => vi.advanceTimersByTimeAsync(0);

describe('UnreadPoller', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('asks the app’s mount, then every poll_secs, revalidating with the ETag', async () => {
    const { poller, seen, requests, urls } = setup([
      () => json({ unread: 3, poll_secs: 30 }, 'W/"unread-3"'),
      () => new Response(null, { status: 304 }),
      () => json({ unread: 1, poll_secs: 30 }, 'W/"unread-1"'),
    ]);
    poller.start();
    await flush();
    expect(urls[0]).toBe('/finexito/api/v1/inbox/unread');
    expect(seen).toEqual([3]);

    await vi.advanceTimersByTimeAsync(29_000);
    expect(requests).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1_000);
    expect(requests).toHaveLength(2);
    expect((requests[1]?.headers as Record<string, string>)['If-None-Match']).toBe('W/"unread-3"');
    expect(seen).toEqual([3]);

    await poller.refresh();
    expect(seen).toEqual([3, 1]);
    poller.stop();
  });

  it('stops for good when the app has no inbox (404)', async () => {
    const { poller, seen, fetchFn } = setup([() => new Response('', { status: 404 })]);
    poller.start();
    await flush();
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    await poller.refresh();
    poller.start();
    await flush();
    expect(fetchFn).toHaveBeenCalledTimes(1);
    expect(seen).toEqual([]);
  });

  it('keeps the count through failures and tries again on the next tick', async () => {
    const { poller, seen, fetchFn } = setup([
      () => json({ unread: 2, poll_secs: 5 }),
      () => new Response('', { status: 502 }),
      () => Promise.reject(new TypeError('offline')),
      () => json({ unread: 0, poll_secs: 5 }),
    ]);
    poller.start();
    await flush();
    await vi.advanceTimersByTimeAsync(5_000);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(seen).toEqual([2]);
    await vi.advanceTimersByTimeAsync(5_000);
    expect(seen).toEqual([2, 0]);
    expect(fetchFn).toHaveBeenCalledTimes(4);
    poller.stop();
  });

  it('does not poll once stopped', async () => {
    const { poller, fetchFn } = setup([() => json({ unread: 0, poll_secs: 1 })]);
    poller.start();
    await flush();
    poller.stop();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(fetchFn).toHaveBeenCalledTimes(1);
  });
});

describe('unreadLabel', () => {
  it('caps at 9+', () => {
    expect(unreadLabel(1)).toBe('1');
    expect(unreadLabel(9)).toBe('9');
    expect(unreadLabel(10)).toBe('9+');
  });
});
