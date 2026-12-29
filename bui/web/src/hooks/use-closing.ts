import { useEffect, useState } from 'react';

/** How long a sheet takes to leave, in ms: `sheetMotion`'s `data-[state=closed]:duration-200`. */
export const SHEET_CLOSE_MS = 200;

export interface Shown<T> {
  readonly item: T;
  /** `false` while it leaves the screen. */
  readonly open: boolean;
}

/**
 * Keeps what left `items` for `ms` longer, marked as closing, so that it can be seen leaving. For
 * people who asked for less motion nothing is kept. Items with the same key are the same thing.
 */
export function useClosing<T>(
  items: readonly T[],
  keyOf: (item: T) => string | number,
  ms = SHEET_CLOSE_MS,
): readonly Shown<T>[] {
  const [last, setLast] = useState(items);
  const [closing, setClosing] = useState<readonly T[]>([]);
  if (items.length !== last.length || items.some((item, i) => item !== last[i])) {
    // State from props, while rendering: the thing that closes must not be gone for a frame.
    const here = new Set(items.map(keyOf));
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    const gone = [...closing, ...last].filter((item) => !here.has(keyOf(item)));
    setLast(items);
    if (gone.length > 0 || closing.length > 0) setClosing(still ? [] : gone);
  }
  useEffect(() => {
    if (closing.length === 0) return undefined;
    const timer = setTimeout(() => {
      setClosing([]);
    }, ms);
    return () => {
      clearTimeout(timer);
    };
  }, [closing, ms]);
  return [
    ...items.map((item) => ({ item, open: true })),
    ...closing.map((item) => ({ item, open: false })),
  ];
}
