/**
 * What lies over the wall, so that the tile it is about stays in view: a sheet from below, a panel at
 * the right. Whatever draws one reports its size with {@link useCovers}.
 */
import { useEffect } from 'react';

export interface Insets {
  readonly right: number;
  readonly bottom: number;
}

export type ReportCover = (name: string, insets: Insets | null) => void;

/** A panel's distance from the edge of the window (px), and its width. */
export const PANEL_INSET_PX = 20;
export const PANEL_CLASS =
  'inset-y-5 right-5 w-[min(26.25rem,calc(100%-2.5rem))] rounded-sheet border';
/** Under the bar at the top, where coins and "You" stay in view. */
export const PANEL_UNDER_BAR_CLASS = 'top-24';

/** Collects what covers the wall; the largest of each side counts. */
export class Covers {
  private readonly all = new Map<string, Insets>();

  constructor(private readonly onChange: (insets: Insets) => void) {}

  readonly report: ReportCover = (name, insets) => {
    if (insets) this.all.set(name, insets);
    else if (!this.all.delete(name)) return;
    const each = [...this.all.values()];
    this.onChange({
      right: Math.max(0, ...each.map((i) => i.right)),
      bottom: Math.max(0, ...each.map((i) => i.bottom)),
    });
  };
}

/** Reports the size of `el` as `name` for as long as it is there (`null`: it covers nothing). */
export function useCovers(
  el: HTMLElement | null,
  name: string,
  side: 'right' | 'bottom' | null,
  report: ReportCover,
): void {
  useEffect(() => {
    if (!el || side === null || typeof ResizeObserver === 'undefined') return undefined;
    const measure = () => {
      report(
        name,
        side === 'right'
          ? { right: el.offsetWidth + PANEL_INSET_PX, bottom: 0 }
          : { right: 0, bottom: el.offsetHeight },
      );
    };
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => {
      observer.disconnect();
      report(name, null);
    };
  }, [el, name, side, report]);
}
