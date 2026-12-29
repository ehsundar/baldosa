import { useEffect, useLayoutEffect, useRef } from 'react';

/** Movement (px) before a touch becomes a drag: less is a tap. Below what starts a scroll on phones. */
const SLOP_PX = 4;
/** Letting go counts as moving on for this long (ms) at the speed of the finger. */
const THROW_MS = 180;
/** How much of a pull above the tallest stop the sheet follows. */
const RESIST = 0.15;
const SETTLE_MS = 300;
const SETTLE_EASE = 'cubic-bezier(0.32,0.72,0,1)';
/** A sheet that was pulled away but is still here after this long (ms) comes back. */
const STILL_HERE_MS = 700;

/**
 * Where a sheet goes when it is let go: the index of the nearest stop, or -1 to close. `height` is what
 * shows of it (px), `speed` that of the finger (px per ms, down is positive), `stops` ascend.
 */
export function settleAt(height: number, speed: number, stops: readonly number[]): number {
  const to = height - speed * THROW_MS;
  let best = -1;
  let distance = Math.abs(to);
  stops.forEach((stop, i) => {
    if (Math.abs(stop - to) < distance) {
      best = i;
      distance = Math.abs(stop - to);
    }
  });
  return best;
}

export interface SheetDrag {
  /** The heights (px) it can rest at, ascending; asked when a drag begins. */
  readonly stops: (sheet: HTMLElement) => readonly number[];
  /** It was let go at this stop, or pulled away (-1). */
  readonly onSettle: (index: number) => void;
}

interface Drag {
  readonly x: number;
  y: number;
  lastY: number;
  lastT: number;
  speed: number;
  readonly fromBar: boolean;
  readonly atTop: boolean;
  /** Set once it is a drag and not a tap or a scroll. */
  stops: readonly number[] | null;
  height: number;
  shown: number;
}

/** What uses the movement of a finger itself: sliders, drawings, editors, things to drag. */
const OWN_MOVES =
  'input[type="range"], [role="slider"], canvas, [contenteditable="true"], [draggable="true"]';

/** Whether everything that scrolls around `from` inside `sheet` is at its top. */
function atTop(from: Element, sheet: HTMLElement): boolean {
  for (let el: Element | null = from; el && sheet.contains(el); el = el.parentElement) {
    if (el.scrollTop > 0 && /auto|scroll/.test(getComputedStyle(el).overflowY)) return false;
  }
  return true;
}

/**
 * A bottom sheet that follows the finger, as on iOS: its bar (`data-sheet-bar`: the grabber and the
 * header) can be pulled up and down; so can its content, down when it is scrolled to its top and up
 * while the sheet can still grow. `null` turns it off.
 */
export function useSheetDrag(sheet: HTMLElement | null, options: SheetDrag | null): void {
  const latest = useRef(options);
  useLayoutEffect(() => {
    latest.current = options;
  });
  const enabled = options !== null;

  useEffect(() => {
    if (!sheet || !enabled) return undefined;
    let drag: Drag | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const clear = () => {
      clearTimeout(timer);
      for (const p of ['height', 'transform', 'transition']) sheet.style.removeProperty(p);
    };
    clear();

    const show = (height: number, stops: readonly number[]) => {
      const least = stops[0] ?? 0;
      sheet.style.height = `${Math.max(height, least)}px`;
      sheet.style.transform = `translateY(${Math.max(0, least - height)}px)`;
    };
    const animateTo = (height: number, stops: readonly number[]) => {
      sheet.style.transition = `height ${SETTLE_MS}ms ${SETTLE_EASE}, transform ${SETTLE_MS}ms ${SETTLE_EASE}`;
      show(height, stops);
      timer = setTimeout(clear, SETTLE_MS);
    };

    const begin = (target: EventTarget | null, x: number, y: number) => {
      drag = null;
      if (!(target instanceof Element)) return;
      if (target.closest(OWN_MOVES)) return;
      // In the field being typed in, a finger moves the cursor or selects.
      if (target === document.activeElement && target.matches('input, textarea')) return;
      drag = {
        x,
        y,
        lastY: y,
        lastT: performance.now(),
        speed: 0,
        fromBar: target.closest('[data-sheet-bar]') !== null,
        atTop: atTop(target, sheet),
        stops: null,
        height: 0,
        shown: 0,
      };
    };
    /** Whether the movement is the sheet's, so that nothing else may act on it. */
    const move = (x: number, y: number): boolean => {
      if (!drag) return false;
      if (!drag.stops) {
        const dx = Math.abs(x - drag.x);
        const dy = y - drag.y;
        if (Math.max(dx, Math.abs(dy)) < SLOP_PX) return false;
        const stops = latest.current?.stops(sheet) ?? [];
        const height = sheet.offsetHeight;
        const grows = height < (stops.at(-1) ?? 0) - 1;
        if (dx > Math.abs(dy) || !(drag.fromBar || (dy > 0 ? drag.atTop : grows))) {
          drag = null;
          return false;
        }
        clear();
        sheet.style.transition = 'none';
        Object.assign(drag, { stops, height, shown: height, y });
      }
      const now = performance.now();
      const dt = Math.max(1, now - drag.lastT);
      drag.speed = 0.6 * ((y - drag.lastY) / dt) + 0.4 * drag.speed;
      drag.lastY = y;
      drag.lastT = now;
      const stops = drag.stops ?? [];
      const most = stops.at(-1) ?? drag.height;
      const height = drag.height - (y - drag.y);
      drag.shown = height > most ? most + (height - most) * RESIST : height;
      show(drag.shown, stops);
      return true;
    };
    /** Whether there was a drag. */
    const end = (cancelled = false): boolean => {
      const d = drag;
      drag = null;
      if (!d?.stops) return false;
      // A finger that rested before it let go throws nothing.
      const speed = performance.now() - d.lastT > 100 ? 0 : d.speed;
      const { stops, height } = d;
      const index = cancelled ? stops.indexOf(height) : settleAt(d.shown, speed, stops);
      if (index >= 0 || cancelled) {
        animateTo(stops[index] ?? height, stops);
        if (index >= 0) latest.current?.onSettle(index);
        return true;
      }
      // It leaves from where it is (`sheetMotion`), unless whoever closes it does not.
      latest.current?.onSettle(-1);
      timer = setTimeout(() => {
        if (sheet.isConnected && latest.current) animateTo(height, stops);
      }, STILL_HERE_MS);
      return true;
    };

    const onTouchStart = (e: TouchEvent) => {
      const t = e.touches[0];
      if (e.touches.length === 1 && t) begin(e.target, t.clientX, t.clientY);
      else end(true);
    };
    const onTouchMove = (e: TouchEvent) => {
      const t = e.touches[0];
      if (t && e.touches.length === 1 && move(t.clientX, t.clientY) && e.cancelable)
        e.preventDefault();
    };
    const onTouchEnd = () => {
      end();
    };
    const onTouchCancel = () => {
      end(true);
    };

    // A mouse pulls the bar only: elsewhere it selects text.
    const onPointerMove = (e: PointerEvent) => {
      move(e.clientX, e.clientY);
    };
    const onPointerUp = () => {
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('pointerup', onPointerUp);
      if (!end()) return;
      // The click that ends a drag is not a click on the bar.
      const swallow = (e: MouseEvent) => {
        e.stopPropagation();
        e.preventDefault();
      };
      sheet.addEventListener('click', swallow, { capture: true, once: true });
      setTimeout(() => {
        sheet.removeEventListener('click', swallow, { capture: true });
      }, 0);
    };
    const onPointerDown = (e: PointerEvent) => {
      if (e.pointerType !== 'mouse' || e.button !== 0) return;
      if (!(e.target instanceof Element) || !e.target.closest('[data-sheet-bar]')) return;
      begin(e.target, e.clientX, e.clientY);
      window.addEventListener('pointermove', onPointerMove);
      window.addEventListener('pointerup', onPointerUp);
    };

    sheet.addEventListener('touchstart', onTouchStart, { passive: true });
    sheet.addEventListener('touchmove', onTouchMove, { passive: false });
    sheet.addEventListener('touchend', onTouchEnd);
    sheet.addEventListener('touchcancel', onTouchCancel);
    sheet.addEventListener('pointerdown', onPointerDown);
    return () => {
      // Styles stay: a sheet that was pulled away leaves from where it is.
      clearTimeout(timer);
      sheet.removeEventListener('touchstart', onTouchStart);
      sheet.removeEventListener('touchmove', onTouchMove);
      sheet.removeEventListener('touchend', onTouchEnd);
      sheet.removeEventListener('touchcancel', onTouchCancel);
      sheet.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('pointerup', onPointerUp);
    };
  }, [sheet, enabled]);
}
