import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AWAY_MAX_MS, BATCH, EVERY_MS, KEPT, STATS_URL, Stats } from './stats';

let fetchFn: ReturnType<typeof vi.fn<typeof fetch>>;
let stats: Stats;

const sent = (call = 0): { id: string; type: string }[] =>
  (
    JSON.parse(fetchFn.mock.calls[call]?.[1]?.body as string) as {
      events: { id: string; type: string }[];
    }
  ).events;

beforeEach(() => {
  vi.useFakeTimers();
  sessionStorage.clear();
  fetchFn = vi.fn<typeof fetch>(() => Promise.resolve(new Response('{}', { status: 202 })));
  stats = new Stats({ fetchFn, storage: sessionStorage });
});

afterEach(() => {
  stats.dispose();
  vi.useRealTimers();
});

describe('stats', () => {
  it('sends what there is after ten seconds', async () => {
    stats.record('tiles.wall_opened');
    stats.record('tiles.tile_opened', { listing_id: 'a' });
    await vi.advanceTimersByTimeAsync(EVERY_MS - 1);
    expect(fetchFn).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(fetchFn).toHaveBeenCalledOnce();
    expect(fetchFn.mock.calls[0]?.[0]).toBe(STATS_URL);
    expect(sent()).toMatchObject([
      { type: 'tiles.wall_opened' },
      { type: 'tiles.tile_opened', listing_id: 'a' },
    ]);
    await vi.advanceTimersByTimeAsync(EVERY_MS * 3);
    expect(fetchFn).toHaveBeenCalledOnce();
  });

  it('sends ten at once, without waiting', () => {
    for (let i = 0; i < BATCH; i++) stats.record('tiles.wall_opened');
    expect(sent()).toHaveLength(BATCH);
  });

  it('counts once in a visit what is counted once, also on the next page', () => {
    stats.recordOnce('tiles.tile_opened', { listing_id: 'a' });
    stats.recordOnce('tiles.tile_opened', { listing_id: 'a' });
    stats.recordOnce('tiles.tile_opened', { listing_id: 'b' });
    stats.dispose();
    expect(sent()).toHaveLength(2);
    stats = new Stats({ fetchFn, storage: sessionStorage });
    stats.recordOnce('tiles.tile_opened', { listing_id: 'a' });
    stats.dispose();
    expect(fetchFn).toHaveBeenCalledOnce();
  });

  it('sends the same events again when the server was away, and not when it refused them', async () => {
    fetchFn.mockRejectedValueOnce(new TypeError('offline'));
    fetchFn.mockResolvedValueOnce(new Response('', { status: 503 }));
    fetchFn.mockResolvedValueOnce(new Response('', { status: 400 }));
    stats.record('tiles.wall_opened');
    await vi.advanceTimersByTimeAsync(EVERY_MS * 8);
    expect(fetchFn).toHaveBeenCalledTimes(3);
    expect(sent(2)).toEqual(sent(0));
  });

  it('keeps only the newest while there is no connection', async () => {
    fetchFn.mockRejectedValue(new TypeError('offline'));
    for (let i = 0; i < KEPT + 20; i++) stats.record(`tiles.e${i}`);
    await vi.advanceTimersByTimeAsync(EVERY_MS);
    fetchFn.mockClear();
    await vi.advanceTimersByTimeAsync(AWAY_MAX_MS);
    expect(sent()).toHaveLength(KEPT);
    expect(sent().at(-1)).toMatchObject({ type: `tiles.e${KEPT + 19}` });
  });

  it('asks a server that stays away less and less often', async () => {
    fetchFn.mockResolvedValue(new Response('', { status: 502 }));
    stats.record('tiles.wall_opened');
    await vi.advanceTimersByTimeAsync(60 * 60_000);
    expect(fetchFn.mock.calls.length).toBeLessThan(20);
    fetchFn.mockClear();
    for (let i = 0; i < BATCH; i++) stats.record('tiles.wall_opened');
    expect(fetchFn).not.toHaveBeenCalled();
  });

  it('is quiet after it is disposed, also when the last events did not arrive', async () => {
    fetchFn.mockRejectedValue(new TypeError('offline'));
    stats.record('tiles.wall_opened');
    stats.dispose();
    await vi.advanceTimersByTimeAsync(AWAY_MAX_MS * 2);
    expect(fetchFn).toHaveBeenCalledOnce();
  });

  it('sends the rest when the page goes away', () => {
    stats.record('tiles.wall_opened');
    window.dispatchEvent(new Event('pagehide'));
    expect(fetchFn.mock.calls[0]?.[1]).toMatchObject({ keepalive: true });
  });
});
