import { describe, expect, it } from 'vitest';
import { WELCOME_AFTER_MS, WelcomeClock, setWelcomed, welcomed } from './welcome-clock';

const looking = { bare: true, loaded: true, dragging: false };

describe('greeting a visitor', () => {
  it('comes after ten seconds of the bare wall', () => {
    const clock = new WelcomeClock();
    expect(clock.tick(WELCOME_AFTER_MS - 1, looking)).toBe(false);
    expect(clock.tick(1, looking)).toBe(true);
  });

  it('starts when the pictures are there, stops while something is open, and waits for a drag', () => {
    const clock = new WelcomeClock();
    expect(clock.tick(WELCOME_AFTER_MS, { ...looking, loaded: false })).toBe(false);
    expect(clock.tick(WELCOME_AFTER_MS, { ...looking, bare: false })).toBe(false);
    expect(clock.tick(WELCOME_AFTER_MS, { ...looking, dragging: true })).toBe(false);
    expect(clock.tick(1, looking)).toBe(true);
  });

  it('is once per device', () => {
    const all = new Map<string, string>();
    const storage = {
      getItem: (k: string) => all.get(k) ?? null,
      setItem: (k: string, v: string) => void all.set(k, v),
    };
    expect(welcomed(storage)).toBe(false);
    setWelcomed(storage);
    expect(welcomed(storage)).toBe(true);
    expect(welcomed(null)).toBe(true);
  });
});
