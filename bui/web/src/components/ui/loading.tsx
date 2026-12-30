/**
 * Waits whose length nobody knows, drawn with the wall's lights (bui/docs/design-system.md, "Progress,
 * waiting, loading"). `Loading` is short, beside words or in a button; `Waiting` is for a person who cannot
 * go on, and always has words. How much is left is known: `Progress`. Nothing moves with less motion on.
 */
import * as React from 'react';
import { LOADING_AFTER_MS, WAITING_AFTER_MS, useLate } from '../../hooks/use-late';
import { cn } from '../../lib/utils';
import { Button } from './button';

/** Three squares that light in turn, in the brightest gold or, with `text-current`, the text's colour. */
function Loading({
  className,
  size = 'default',
  'aria-label': label = 'Loading',
  ...props
}: Omit<React.ComponentProps<'span'>, 'children'> & { size?: 'default' | 'lg' }) {
  return (
    <span
      role="status"
      aria-label={label}
      data-slot="loading"
      className={cn(
        'inline-flex shrink-0 text-success',
        size === 'lg' ? 'gap-1.5' : 'gap-1',
        className,
      )}
      {...props}
    >
      {[1, 0.6, 0.3].map((opacity, i) => (
        <span
          key={i}
          className={cn(
            'animate-blink rounded-square bg-current motion-reduce:animate-none',
            size === 'lg' ? 'size-3' : 'size-2',
          )}
          style={{ opacity, animationDelay: `${i * 150}ms` }}
        />
      ))}
    </span>
  );
}

/** What is on the screen is being fetched again, or its successor is: at the top, over everything. */
function LoadingOver({ className, ...props }: React.ComponentProps<'div'>) {
  const late = useLate(true, LOADING_AFTER_MS);
  return late ? (
    <div
      className={cn(
        'pointer-events-none inset-x-0 top-[calc(0.5rem+env(safe-area-inset-top))] z-50 flex justify-center',
        className,
      )}
      {...props}
    >
      <span className="rounded-md bg-sidebar px-3 py-2 ring-1 ring-border">
        <Loading className="flex" />
      </span>
    </div>
  ) : null;
}

/** The cells of a 3 × 3 square in the order the light walks round its hole. */
const RING = [0, 1, 2, 5, 8, 7, 6, 3] as const;
const WALK_MS = 1600;

/** One light that walks round eight squares, like the hole of the coin. Give it words, or use `WaitingFor`. */
function Waiting({ className, ...props }: Omit<React.ComponentProps<'span'>, 'children'>) {
  return (
    <span
      aria-hidden="true"
      data-slot="waiting"
      className={cn('grid size-14 shrink-0 grid-cols-3 grid-rows-3 gap-[6%]', className)}
      {...props}
    >
      {Array.from({ length: 9 }, (_, i) => {
        const step = RING.indexOf(i as (typeof RING)[number]);
        return step < 0 ? (
          <span key={i} />
        ) : (
          <span
            key={i}
            className={cn(
              'animate-walk rounded-square motion-reduce:animate-none',
              step === 0 ? 'bg-primary' : 'bg-secondary',
            )}
            style={{ animationDelay: `${(step * WALK_MS) / RING.length - WALK_MS}ms` }}
          />
        );
      })}
    </span>
  );
}

const STILL_TRYING_AFTER_MS = 10_000;
const WAY_OUT_AFTER_MS = 30_000;

/**
 * A wait that keeps a person from going on: nothing for a second, then what is happening, "Still trying"
 * after 10 seconds, and a way out after 30.
 */
function WaitingFor({
  title,
  text,
  onRetry,
  retryLabel = 'Try again',
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'title' | 'children'> & {
  title: string;
  text: string;
  onRetry: () => void;
  retryLabel?: string;
}) {
  const shown = useLate(true, WAITING_AFTER_MS);
  const slow = useLate(true, STILL_TRYING_AFTER_MS);
  const stuck = useLate(true, WAY_OUT_AFTER_MS);
  return (
    <div data-slot="waiting-for" className={cn('flex items-center gap-4.5', className)} {...props}>
      {shown && <Waiting />}
      <div className="flex min-w-0 flex-col items-start gap-1">
        {/* Here from the start, so that a screen reader hears it change. */}
        <div role="status">
          {shown && (
            <>
              <p className="text-title font-semibold">{title}</p>
              <p className="text-body text-muted-foreground">{slow ? 'Still trying' : text}</p>
            </>
          )}
        </div>
        {stuck && (
          <Button variant="secondary" className="mt-2" onClick={onRetry}>
            {retryLabel}
          </Button>
        )}
      </div>
    </div>
  );
}

export { Loading, LoadingOver, Waiting, WaitingFor };
