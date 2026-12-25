import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Autosaver, type SaveOutcome, type SaveState } from './autosave';

/** A saver whose saves end when the test says so. */
function saver(delayMs = 1000) {
  const ends: ((o: SaveOutcome) => void)[] = [];
  const states: SaveState[] = [];
  const save = vi.fn(() => new Promise<SaveOutcome>((r) => ends.push(r)));
  const s = new Autosaver({
    delayMs,
    save,
    onState: (x) => states.push(x),
    retryMs: [2000, 5000],
  });
  const end = async (o: SaveOutcome) => {
    ends.shift()?.(o);
    await vi.advanceTimersByTimeAsync(0);
  };
  return { s, save, states, end };
}

describe('Autosaver', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('saves once people pause, one save at a time', async () => {
    const { s, save, states, end } = saver();
    s.touch();
    await vi.advanceTimersByTimeAsync(900);
    s.touch();
    await vi.advanceTimersByTimeAsync(900);
    expect(save).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(100);
    expect(save).toHaveBeenCalledTimes(1);
    // More is written while it saves: a second save follows the first.
    s.touch();
    await vi.advanceTimersByTimeAsync(1000);
    expect(save).toHaveBeenCalledTimes(1);
    await end('saved');
    await vi.advanceTimersByTimeAsync(1000);
    expect(save).toHaveBeenCalledTimes(2);
    await end('saved');
    expect(states).toEqual(['waiting', 'saving', 'waiting', 'saving', 'saved']);
    expect(s.dirty).toBe(false);
  });

  it('flushes what is under way and what came after it', async () => {
    const { s, save, end } = saver();
    s.touch();
    const flushed = s.flush();
    expect(save).toHaveBeenCalledTimes(1);
    s.touch();
    await end('saved');
    expect(save).toHaveBeenCalledTimes(2);
    await end('saved');
    await expect(flushed).resolves.toBe(true);
    await expect(s.flush()).resolves.toBe(true);
    expect(save).toHaveBeenCalledTimes(2);
  });

  it('tries again while the network is away', async () => {
    const { s, save, end } = saver();
    s.touch();
    const flushed = s.flush();
    await end('retry');
    await expect(flushed).resolves.toBe(false);
    expect(s.state).toBe('retrying');
    await vi.advanceTimersByTimeAsync(2000);
    expect(save).toHaveBeenCalledTimes(2);
    await end('retry');
    s.wake();
    expect(save).toHaveBeenCalledTimes(3);
    await end('saved');
    expect(s.state).toBe('saved');
  });

  it('stops on a refusal until the text changes, and on a conflict until it is settled', async () => {
    const { s, save, end } = saver();
    s.touch();
    void s.flush();
    await end('stopped');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(save).toHaveBeenCalledTimes(1);
    s.touch();
    await vi.advanceTimersByTimeAsync(1000);
    expect(save).toHaveBeenCalledTimes(2);
    await end('saved');

    s.touch();
    s.hold();
    s.touch();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(save).toHaveBeenCalledTimes(2);
    await expect(s.flush()).resolves.toBe(false);
    s.release();
    await vi.advanceTimersByTimeAsync(0);
    expect(save).toHaveBeenCalledTimes(3);
  });
});
