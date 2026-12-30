/**
 * The navigator's stack over the wall (bui/docs/server-driven-ui.md §4.1): a side panel at ≥ 900 px, a
 * bottom sheet with `medium` / `large` detents below, and a full-viewport layer for `full_screen` and
 * `root` screens. Screens under the top one stay mounted (hidden) so their form state and scroll
 * position survive a push and Back. Not modal: the wall can be moved beside it; a tap on the wall opens
 * another tile beside a side panel, and closes a bottom sheet.
 *
 * Focus: a newly shown screen focuses its title; closing the panel gives focus back.
 */
import { useCallback, useEffect, useRef, useState } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import { BuiScreen, type Detent } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { Loading, LoadingOver } from '@ehsandar/bui/components/ui/loading';
import { SheetGrabber, sheetMotion } from '@ehsandar/bui/components/ui/sheet';
import { useClosing } from '@ehsandar/bui/hooks/use-closing';
import { useSheetDrag } from '@ehsandar/bui/hooks/use-sheet-drag';
import { cn } from '@ehsandar/bui/lib/utils';
import { PANEL_CLASS, PANEL_UNDER_BAR_CLASS, useCovers, type ReportCover } from './covers';
import type { Entry } from './navigator';

/** What a fully open sheet leaves of the wall above it (px), besides the status bar. */
const LARGE_GAP_PX = 56;

/** A half open sheet is as tall as its content, up to this much of the screen. */
const MEDIUM_MOST = 0.62;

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
  /** Told what of the wall is covered. */
  readonly report?: ReportCover;
  /** On a wide window: leaves the bar at the top in view. */
  readonly underBar?: boolean;
  /** Where the row, or the card around it, leads that the pointer or the focus is on. */
  readonly onPoint?: (route: string | null) => void;
}

const nobody: ReportCover = () => undefined;

export function Panel({
  entries: current,
  busy,
  wide,
  onBack,
  onClose,
  onRetry,
  report = nobody,
  underBar = false,
  onPoint,
}: PanelProps) {
  // A closed panel stays for a moment, to be seen leaving; it takes no part in anything meanwhile.
  const [shown] = useClosing(current.length > 0 ? [current] : [], () => 'panel');
  const entries = shown?.item ?? current;
  const open = shown?.open ?? false;
  const top = entries.at(-1) ?? null;
  const allowed = detentsOf(top);
  const [chosen, setChosen] = useState<Detent>('medium');
  const detent = allowed.includes(chosen) ? chosen : (allowed[0] ?? 'medium');
  const layer = useRef<HTMLDivElement | null>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const shownKey = useRef<number | null>(null);
  const [sheet, setSheet] = useState<HTMLDivElement | null>(null);
  const bindLayer = useCallback((el: HTMLDivElement | null) => {
    layer.current = el;
    setSheet(el);
  }, []);

  const full = top !== null && (top.presentation === 'full_screen' || top.presentation === 'root');
  const halfOpen = top !== null && !full && !wide && detent === 'medium';
  const setDetent = (d: Detent) => {
    if (allowed.includes(d)) setChosen(d);
  };

  // A fully open sheet covers nearly everything: the tile stays where the half open one left it.
  useCovers(
    open && !full && (wide || detent === 'medium') ? sheet : null,
    'panel',
    wide ? 'right' : 'bottom',
    report,
  );

  /** How tall the sheet was when it was last half open. */
  const mediumPx = useRef<number | null>(null);
  const stops = (['medium', 'large'] as const).filter((d) => allowed.includes(d));
  useSheetDrag(
    sheet,
    open && !full && !wide
      ? {
          stops: (el) => {
            // The sheet stands on the bottom of the screen.
            const screen = el.getBoundingClientRect().bottom;
            const bar = parseFloat(getComputedStyle(el).getPropertyValue('--status-bar')) || 0;
            if (halfOpen) mediumPx.current = el.offsetHeight;
            const medium = mediumPx.current ?? screen * MEDIUM_MOST;
            const heights = { medium, large: screen - LARGE_GAP_PX - bar };
            return stops.map((d) => heights[d]);
          },
          onSettle: (index) => {
            const d = stops[index];
            if (d) setDetent(d);
            else onClose();
          },
        }
      : null,
  );

  // Focus follows the top screen; closing gives it back.
  useEffect(() => {
    const key = open ? (top?.key ?? null) : null;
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

  // Once it is gone: the next one starts small again.
  if (!top && chosen !== 'medium') setChosen('medium');
  // Screens over everything do not slide, so they leave at once.
  if (!top || (full && !open)) {
    return busy ? <LoadingOver className="fixed" /> : null;
  }

  const motion = full ? '' : sheetMotion(wide ? 'right' : 'bottom');
  const placement = full
    ? 'inset-0 pt-[env(safe-area-inset-top)]'
    : wide
      ? cn(PANEL_CLASS, underBar && PANEL_UNDER_BAR_CLASS)
      : cn(
          'inset-x-0 bottom-0 mx-auto rounded-t-sheet border-t min-[600px]:max-w-120 pb-[env(safe-area-inset-bottom)] transition-[height] [--status-bar:env(safe-area-inset-top)]',
          detent === 'medium' ? 'max-h-[62%]' : 'h-[calc(100%-3.5rem-env(safe-area-inset-top))]',
        );

  return (
    <div
      ref={bindLayer}
      role="dialog"
      aria-modal={full}
      aria-label={top.screen?.title ?? 'Details'}
      data-state={open ? 'open' : 'closed'}
      inert={!open}
      className={cn(
        'fixed z-20 flex flex-col overflow-hidden bg-background shadow-lg',
        motion,
        placement,
      )}
      onPointerOver={(e) => {
        if (e.pointerType !== 'touch') onPoint?.(leadsTo(e.target));
      }}
      onPointerLeave={() => onPoint?.(null)}
      onFocus={(e) => onPoint?.(leadsTo(e.target))}
      onWheel={(e) => {
        if (halfOpen && e.deltaY > 0 && allowed.includes('large')) setDetent('large');
      }}
    >
      {!full && !wide && (
        <SheetGrabber
          aria-label={detent === 'medium' ? 'Expand' : 'Collapse'}
          onClick={() => {
            setDetent(detent === 'medium' ? 'large' : 'medium');
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowUp') setDetent('large');
            else if (e.key === 'ArrowDown') setDetent('medium');
            else return;
            e.preventDefault();
          }}
        />
      )}
      <div className={cn('relative min-h-0', halfOpen ? 'flex flex-col' : 'flex-1')}>
        {entries.map((entry, index) => {
          const isTop = index === entries.length - 1;
          if (!entry.screen) {
            return isTop ? (
              <EntryState
                key={entry.key}
                entry={entry}
                fill={!halfOpen}
                onClose={onClose}
                onRetry={onRetry}
              />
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
              data-sheet-scroll={full ? undefined : wide ? 'side' : 'bottom'}
              className={cn(
                'overflow-y-auto px-5',
                halfOpen ? 'min-h-0' : 'absolute inset-0',
                full && 'pt-2',
              )}
            >
              <div
                className={cn(
                  'flex flex-col',
                  !halfOpen && 'min-h-full',
                  full && 'mx-auto max-w-2xl',
                )}
              >
                <BuiScreen
                  screen={entry.screen}
                  leading={
                    back ? (
                      <Button variant="secondary" size="icon" aria-label="Back" onClick={onBack}>
                        <BuiIcon icon="back" />
                      </Button>
                    ) : null
                  }
                  trailing={
                    close ? (
                      <Button variant="secondary" size="icon" aria-label="Close" onClick={onClose}>
                        <BuiIcon icon="close" />
                      </Button>
                    ) : null
                  }
                />
              </div>
            </div>
          );
        })}
        {busy && <LoadingOver className="absolute" />}
      </div>
    </div>
  );
}

/** The route of the row under `target`, or of the first one in the card around it. */
function leadsTo(target: EventTarget): string | null {
  if (!(target instanceof Element)) return null;
  const row =
    target.closest<HTMLElement>('[data-leads-to]') ??
    target.closest('[data-slot="card"]')?.querySelector<HTMLElement>('[data-leads-to]');
  return row?.dataset.leadsTo ?? null;
}

function EntryState({
  entry,
  fill,
  onClose,
  onRetry,
}: {
  entry: Entry;
  fill: boolean;
  onClose: () => void;
  onRetry: (e: Entry) => void;
}) {
  return (
    <div
      data-entry={entry.key}
      role="status"
      className={cn(
        'grid place-items-center p-8 text-center',
        fill ? 'absolute inset-0' : 'min-h-60',
      )}
    >
      {entry.status === 'error' ? (
        <div className="flex flex-col items-center gap-4">
          <p tabIndex={-1} className="text-body outline-none">
            {entry.error}
          </p>
          <div className="flex gap-2">
            <Button variant="secondary" onClick={onClose}>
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
          <Loading size="lg" aria-hidden />
          <p tabIndex={-1} className="text-body outline-none">
            Loading…
          </p>
        </div>
      )}
    </div>
  );
}
