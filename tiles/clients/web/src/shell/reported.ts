/**
 * The pictures somebody reported here, hidden from them on this device (ADR-0068): "until we've looked", so
 * no longer than `HIDDEN_MS`, or until they ask to see one anyway.
 */
import { BUI_VERSION, type Screen } from '@ehsandar/bui';
import type { Tile } from '../grid/math';
import { tileRoute } from './tile-sheet';

const KEY = 'tiles.reported';
/** By then somebody has looked, and what is still there may stay. */
export const HIDDEN_MS = 7 * 24 * 60 * 60 * 1000;
/** The newest ones that are remembered. */
export const REMEMBERED = 200;

type Kept = Pick<Storage, 'getItem' | 'setItem'>;

export class ReportedPictures {
  /** When each was reported (ms since the epoch), by listing. */
  private readonly since = new Map<string, number>();

  constructor(
    private readonly storage: Kept | null,
    private readonly now: () => number = Date.now,
  ) {
    try {
      const kept: unknown = JSON.parse(storage?.getItem(KEY) ?? '[]');
      for (const pair of Array.isArray(kept) ? (kept as unknown[]) : []) {
        if (!Array.isArray(pair)) continue;
        const [listing, at] = pair as unknown[];
        if (typeof listing === 'string' && typeof at === 'number') this.since.set(listing, at);
      }
    } catch {
      // Nothing is hidden, then.
    }
  }

  readonly has = (listing: string): boolean => {
    const at = this.since.get(listing);
    return at !== undefined && this.now() - at < HIDDEN_MS;
  };

  add(listing: string): void {
    this.since.delete(listing);
    this.since.set(listing, this.now());
    this.keep();
  }

  /** "Show it anyway". */
  forget(listing: string): void {
    if (this.since.delete(listing)) this.keep();
  }

  private keep(): void {
    for (const listing of [...this.since.keys()]) {
      if (this.since.size > REMEMBERED || !this.has(listing)) this.since.delete(listing);
    }
    try {
      this.storage?.setItem(KEY, JSON.stringify([...this.since]));
    } catch {
      // Hidden until the page is closed.
    }
  }
}

const SHOW = /^\/tile\/(-?\d+)\/(-?\d+)\/show$/u;

/** The tile of "Show it anyway" (a route that is answered on the device). */
export function shownAnyway(route: string): Tile | null {
  const m = SHOW.exec(route);
  return m ? { x: Number(m[1]), y: Number(m[2]) } : null;
}

/** The sheet of a tile whose picture they reported. */
export function reportedSheet(x: number, y: number, listing: string): Screen {
  return {
    bui: BUI_VERSION,
    id: 'tile',
    route: tileRoute(x, y),
    presentation: 'sheet',
    title: 'Hidden for you',
    detents: ['medium', 'large'],
    refresh: { keys: [`tile:${x}:${y}`, `listing:${listing}`] },
    body: [
      {
        type: 'empty_state',
        icon: 'hide',
        title: 'You reported this picture',
        message: 'It’s hidden for you until we’ve looked.',
      },
      {
        type: 'button',
        label: 'Show it anyway',
        style: 'plain',
        action: { type: 'navigate', route: `${tileRoute(x, y)}/show` },
      },
    ],
  };
}
