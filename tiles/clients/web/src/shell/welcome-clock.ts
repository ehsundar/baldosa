/**
 * When a visitor is greeted: once per device, after ten seconds of looking at the wall and nothing else.
 * Anything over the wall stops the clock, and it never comes in the middle of a drag.
 */
export const WELCOME_AFTER_MS = 10_000;
/** How often the clock is looked at. */
export const WELCOME_TICK_MS = 500;

export interface Looking {
  /** Nothing is over the wall, and nobody is signed in. */
  readonly bare: boolean;
  /** The first pictures are there. */
  readonly loaded: boolean;
  readonly dragging: boolean;
}

export class WelcomeClock {
  private looked = 0;
  private loaded = false;

  /** `ms` more have gone by; `true` when it is time. */
  tick(ms: number, now: Looking): boolean {
    this.loaded ||= now.loaded;
    if (!now.bare || !this.loaded) return false;
    this.looked += ms;
    return this.looked >= WELCOME_AFTER_MS && !now.dragging;
  }
}

const SEEN_KEY = 'tiles.welcome';

/** Whether this device has been greeted; without storage it counts as greeted. */
export function welcomed(storage: Pick<Storage, 'getItem'> | null): boolean {
  try {
    return storage?.getItem(SEEN_KEY) !== null;
  } catch {
    return true;
  }
}

export function setWelcomed(storage: Pick<Storage, 'setItem'> | null): void {
  try {
    storage?.setItem(SEEN_KEY, 'seen');
  } catch {
    // Greeted again next time, then.
  }
}
