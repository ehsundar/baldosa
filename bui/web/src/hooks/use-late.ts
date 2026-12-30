import { useEffect, useState } from 'react';

/** When a wait is shown at all (bui/docs/design-system.md, "Progress, waiting, loading"), in ms. */
export const LOADING_AFTER_MS = 300;
export const WAITING_AFTER_MS = 1000;

/** `on`, once it has been on for `ms` without a break: what is over sooner never flickers. */
export function useLate(on: boolean, ms: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!on) return undefined;
    const timer = setTimeout(() => {
      setLate(true);
    }, ms);
    return () => {
      clearTimeout(timer);
      setLate(false);
    };
  }, [on, ms]);
  return on && late;
}
