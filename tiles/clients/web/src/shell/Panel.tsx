/**
 * The navigator's stack over the wall (bui/docs/server-driven-ui.md §4.1): a side panel at ≥ 900 px, a
 * bottom sheet with `medium` / `large` detents below, and a full-viewport layer for `full_screen` and
 * `root` screens. Screens under the top one stay mounted (hidden) so their form state and scroll
 * position survive a push and Back. Not modal: the wall stays usable beside a panel.
 *
 * Focus: a newly shown screen focuses its title; closing the panel gives focus back.
 */
import { useEffect, useRef, useState } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import { BuiScreen, type Detent } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { Spinner } from '@ehsandar/bui/components/ui/spinner';
import { cn } from '@ehsandar/bui/lib/utils';
import type { Entry } from './navigator';

/** How far (px) the content of a half-open sheet must be swiped up before the sheet opens fully. */
const SCROLL_EXPAND_PX = 8;

/** The top screen's detents; unknown ones (a newer server) are ignored (§9). */
export function detentsOf(entry: Entry | null): Detent[] {
  const known: readonly string[] = ['medium', 'large'];
  const d = (entry?.screen?.detents ?? []).filter((x: string) => known.includes(x));
  return d.length > 0 ? d : ['medium', 'large'];
}

export interface PanelProps {
  readonly entries: readonly Entry[];
  readonly busy: boolean;
  readonly wide: boolean;
  readonly onBack: () => void;
  readonly onClose: () => void;
  readonly onRetry: (entry: Entry) => void;
}

export function Panel({ entries, busy, wide, onBack, onClose, onRetry }: PanelProps) {
  const top = entries.at(-1) ?? null;
  const allowed = detentsOf(top);
  const [chosen, setChosen] = useState<Detent>('medium');
  const detent = allowed.includes(chosen) ? chosen : (allowed[0] ?? 'medium');
  const layer = useRef<HTMLDivElement | null>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const shownKey = useRef<number | null>(null);
  const dragStartY = useRef<number | null>(null);
  const touchStartY = useRef<number | null>(null);

  const full = top !== null && (top.presentation === 'full_screen' || top.presentation === 'root');
  const halfOpen = top !== null && !full && !wide && detent === 'medium';
  const setDetent = (d: Detent) => {
    if (allowed.includes(d)) setChosen(d);
  };

  // Focus follows the top screen; closing gives it back.
  useEffect(() => {
    const key = top?.key ?? null;
    if (key === shownKey.current) return;
    const wasOpen = shownKey.current !== null;
    shownKey.current = key;
    if (key === null) {
      const back = returnFocus.current;
      returnFocus.current = null;
      if (back?.isConnected) back.focus();
      return;
    }
    if (!wasOpen && document.activeElement instanceof HTMLElement) {
      returnFocus.current = document.activeElement;
    }
    layer.current
      ?.querySelector<HTMLElement>(
        `[data-entry="${key}"] h1, [data-entry="${key}"] [tabindex="-1"]`,
      )
      // No scrolling: the layer clips its content, and a scroll would hide the sheet's handle.
      ?.focus({ preventScroll: true });
  });

  if (!top) {
    return busy ? (
      <div
        className="fixed inset-x-0 top-0 z-50 h-0.5 animate-pulse bg-brand"
        role="progressbar"
        aria-label="Loading"
      />
    ) : null;
  }

  const placement = full
    ? 'inset-0 pt-[env(safe-area-inset-top)]'
    : wide
      ? 'inset-y-0 right-0 w-[min(28rem,100%)] border-l pt-[env(safe-area-inset-top)]'
      : cn(
          'inset-x-0 bottom-0 rounded-t-xl border-t pb-[env(safe-area-inset-bottom)] transition-[height] duration-300',
          detent === 'medium' ? 'h-1/2' : 'h-[calc(100%-3.5rem-env(safe-area-inset-top))]',
        );

  return (
    <div
      ref={layer}
      role="dialog"
      aria-modal={full}
      aria-label={top.screen?.title ?? 'Details'}
      className={cn('fixed z-20 flex flex-col overflow-hidden bg-background shadow-lg', placement)}
      onWheel={(e) => {
        if (halfOpen && e.deltaY > 0 && allowed.includes('large')) setDetent('large');
      }}
      onTouchStart={(e) => {
        touchStartY.current = e.touches.length === 1 ? (e.touches[0]?.clientY ?? null) : null;
      }}
      onTouchMove={(e) => {
        const start = touchStartY.current;
        const y = e.touches[0]?.clientY;
        if (start === null || y === undefined || !halfOpen) return;
        if (start - y < SCROLL_EXPAND_PX || !allowed.includes('large')) return;
        touchStartY.current = null;
        setDetent('large');
      }}
    >
      {!full && !wide && (
        <button
          type="button"
          aria-label={detent === 'medium' ? 'Expand' : 'Collapse'}
          className="mx-auto my-2 h-1.5 w-10 shrink-0 cursor-grab touch-none rounded-full bg-muted-foreground/40"
          onKeyDown={(e) => {
            if (e.key === 'ArrowUp') setDetent('large');
            else if (e.key === 'ArrowDown') setDetent('medium');
            else return;
            e.preventDefault();
          }}
          onPointerDown={(e) => {
            dragStartY.current = e.clientY;
            e.currentTarget.setPointerCapture(e.pointerId);
          }}
          onPointerUp={(e) => {
            const start = dragStartY.current;
            dragStartY.current = null;
            if (start === null) return;
            const dy = e.clientY - start;
            if (Math.abs(dy) < 8) setDetent(detent === 'medium' ? 'large' : 'medium');
            else if (dy < 0) setDetent('large');
            else if (detent === 'large') setDetent('medium');
            else onClose();
          }}
        />
      )}
      <div className="relative min-h-0 flex-1">
        {entries.map((entry, index) => {
          const isTop = index === entries.length - 1;
          if (!entry.screen) {
            return isTop ? (
              <EntryState key={entry.key} entry={entry} onClose={onClose} onRetry={onRetry} />
            ) : null;
          }
          const back = index > 0 && entry.presentation !== 'root';
          const close = entry.presentation !== 'root';
          return (
            <div
              // The route too: a screen that replaces another starts at its top, not where that was scrolled to.
              key={`${entry.key} ${entry.route}`}
              data-entry={entry.key}
              hidden={!isTop}
              aria-hidden={!isTop || undefined}
              className="absolute inset-0 overflow-y-auto px-4 pt-2"
            >
              <div className={cn('flex min-h-full flex-col', full && 'mx-auto max-w-2xl')}>
                <BuiScreen
                  screen={entry.screen}
                  leading={
                    back ? (
                      <Button variant="ghost" size="icon" aria-label="Back" onClick={onBack}>
                        <BuiIcon icon="back" />
                      </Button>
                    ) : null
                  }
                  trailing={
                    close ? (
                      <Button variant="ghost" size="icon" aria-label="Close" onClick={onClose}>
                        <BuiIcon icon="close" />
                      </Button>
                    ) : null
                  }
                />
              </div>
            </div>
          );
        })}
        {busy && (
          <div
            className="absolute inset-x-0 top-0 h-0.5 animate-pulse bg-brand"
            role="progressbar"
            aria-label="Loading"
          />
        )}
      </div>
    </div>
  );
}

function EntryState({
  entry,
  onClose,
  onRetry,
}: {
  entry: Entry;
  onClose: () => void;
  onRetry: (e: Entry) => void;
}) {
  return (
    <div
      data-entry={entry.key}
      role="status"
      className="absolute inset-0 grid place-items-center p-8 text-center"
    >
      {entry.status === 'error' ? (
        <div className="flex flex-col items-center gap-4">
          <p tabIndex={-1} className="text-sm outline-none">
            {entry.error}
          </p>
          <div className="flex gap-2">
            <Button variant="outline" onClick={onClose}>
              Close
            </Button>
            <Button
              onClick={() => {
                onRetry(entry);
              }}
            >
              Try again
            </Button>
          </div>
        </div>
      ) : (
        <div className="flex flex-col items-center gap-3 text-muted-foreground">
          <Spinner />
          <p tabIndex={-1} className="text-sm outline-none">
            Loading…
          </p>
        </div>
      )}
    </div>
  );
}
