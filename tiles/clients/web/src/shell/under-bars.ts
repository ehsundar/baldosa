/**
 * The wall under Safari's bars on an iPhone. Safari gives a page the screen between its bars, and shows
 * what the page has beyond that beneath them: blurred under the clock, through glass at the bottom. Only
 * for what scrolls with the page, though, and there is nothing above its beginning. So the wall is a part
 * of the page that is `BLEED_PX` taller at both ends, and the page rests scrolled by that much.
 *
 * The installed app has the whole screen already, and other browsers show nothing under their bars.
 */
import { useEffect, useState } from 'react';

/** More than Safari's bars take (62 px above, 98 px below on an iPhone 17), the same at both ends so that
 * the wall's middle is the middle of what is seen. */
export const BLEED_PX = 100;
/** Phones only: on an iPad Safari's bars are arranged differently. */
const PHONE_MAX_PX = 600;

function onAnIphone(): boolean {
  return (
    CSS.supports('-webkit-touch-callout', 'none') &&
    Math.min(screen.width, screen.height) < PHONE_MAX_PX &&
    !window.matchMedia('(display-mode: standalone)').matches
  );
}

const typing = (): boolean =>
  document.activeElement?.matches('input, textarea, [contenteditable="true"]') ?? false;

/** Whether the wall runs under the browser's bars; keeps the page where that shows. */
export function useWallUnderBars(): boolean {
  const [under] = useState(onAnIphone);
  useEffect(() => {
    if (!under) return undefined;
    const root = document.documentElement;
    const before = { height: root.style.height, overflow: root.style.overflow };
    root.style.height = `calc(100dvh + ${2 * BLEED_PX}px)`;
    root.style.overflow = 'hidden';
    history.scrollRestoration = 'manual';
    // A tap on the clock scrolls to the top, and the keyboard scrolls to what is typed in.
    const hold = () => {
      if (window.scrollY !== BLEED_PX && !typing()) window.scrollTo(0, BLEED_PX);
    };
    const later = () => {
      setTimeout(hold, 0);
    };
    hold();
    window.addEventListener('scroll', hold, { passive: true });
    window.addEventListener('resize', hold);
    window.addEventListener('pageshow', hold);
    document.addEventListener('focusout', later);
    return () => {
      window.removeEventListener('scroll', hold);
      window.removeEventListener('resize', hold);
      window.removeEventListener('pageshow', hold);
      document.removeEventListener('focusout', later);
      Object.assign(root.style, before);
    };
  }, [under]);
  return under;
}
