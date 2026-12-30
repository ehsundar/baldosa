/**
 * Stats (bui/docs/design-system.md, "Stats"): a number and what it counts, in words. A chart only when the
 * shape over time matters. One colour, gold; the brightest only for the day being looked at.
 */
import * as React from 'react';
import { cn } from '../../lib/utils';
import { formatCount } from '../../protocol/format';
import { Skeleton } from './skeleton';

/** `label` says what is counted ("people opened it"), `change` how it moved, in words and without arrows. */
function Stat({
  value,
  label,
  change,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & {
  /** `null` while it loads. Text for what is not a count, such as "62%". */
  value: number | string | null;
  label: string;
  change?: string;
}) {
  return (
    <div
      data-slot="stat"
      aria-busy={value === null || undefined}
      className={cn('flex min-w-0 flex-1 flex-col gap-0.5', className)}
      {...props}
    >
      {value === null ? (
        <Skeleton className="my-0.5 h-6 w-12" />
      ) : (
        <span className="text-title font-semibold tabular-nums">
          {typeof value === 'number' ? formatCount(value) : value}
        </span>
      )}
      <span className="text-small text-muted-foreground">{label}</span>
      {change !== undefined && <span className="text-small font-medium">{change}</span>}
    </div>
  );
}

/** The tallest column, in squares. */
const TALLEST = 8;

/** How many one square stands for: 1, 2, 5, 10, 20, 50… so that no day is taller than `TALLEST`. */
export function squareUnit(most: number): number {
  if (!Number.isFinite(most)) return 1;
  for (let ten = 1; ; ten *= 10) {
    for (const step of [1, 2, 5]) if (most <= step * ten * TALLEST) return step * ten;
  }
}

export interface Day {
  /** Read out and shown with the number, such as "Sat 27 March". */
  readonly label: string;
  readonly value: number;
}

/**
 * A column of squares per day. Pointing at a day, pressing it or reaching it with the keyboard shows its number;
 * a screen reader hears a list of days and numbers.
 */
function DayChart({
  days,
  label,
  first,
  last,
  className,
  ...props
}: Omit<React.ComponentProps<'figure'>, 'children'> & {
  days: readonly Day[];
  /** What is counted: "Tiles going up each day". */
  label: string;
  /** Under the first and the last day: "16 March", "Today". */
  first: string;
  last: string;
}) {
  const [shown, setShown] = React.useState<number | null>(null);
  const unit = squareUnit(Math.max(0, ...days.map((d) => d.value)));
  return (
    <figure
      aria-label={label}
      data-slot="day-chart"
      className={cn('flex flex-col gap-2', className)}
      {...props}
    >
      {unit > 1 && (
        <p className="text-small text-muted-foreground">One square is {formatCount(unit)}</p>
      )}
      <ul
        className="flex items-end gap-1 pt-9"
        onPointerLeave={() => {
          setShown(null);
        }}
      >
        {days.map((day, i) => {
          const squares = day.value / unit;
          const here = shown === i;
          return (
            <li key={i} className="relative min-w-0 flex-1">
              <button
                type="button"
                aria-label={`${day.label}: ${day.value}`}
                className="flex w-full flex-col-reverse gap-1 rounded-sm focus-ring"
                onPointerEnter={() => {
                  setShown(i);
                }}
                onFocus={() => {
                  setShown(i);
                }}
                onBlur={() => {
                  setShown(null);
                }}
                onClick={() => {
                  setShown(i);
                }}
              >
                {/* An unlit square is a day with none. */}
                {Array.from({ length: Math.max(1, Math.ceil(squares)) }, (_, n) => (
                  <span
                    key={n}
                    data-square=""
                    className="relative aspect-square w-full overflow-hidden rounded-square bg-secondary"
                  >
                    <span
                      className={cn(
                        'absolute inset-x-0 bottom-0',
                        here ? 'bg-primary' : 'bg-brand',
                      )}
                      style={{ height: `${Math.min(1, Math.max(0, squares - n)) * 100}%` }}
                    />
                  </span>
                ))}
              </button>
              {here && (
                <span
                  aria-hidden="true"
                  className={cn(
                    'pointer-events-none absolute bottom-[calc(100%+0.5rem)] z-10 rounded-md bg-foreground px-2.5 py-1 text-small font-semibold whitespace-nowrap text-background tabular-nums',
                    // Kept inside the chart at both of its ends.
                    i < days.length / 3
                      ? 'left-0'
                      : i >= (days.length * 2) / 3
                        ? 'right-0'
                        : 'left-1/2 -translate-x-1/2',
                  )}
                >
                  {day.label}: {formatCount(day.value)}
                </span>
              )}
            </li>
          );
        })}
      </ul>
      <div aria-hidden="true" className="flex justify-between text-small text-muted-foreground">
        <span>{first}</span>
        <span>{last}</span>
      </div>
    </figure>
  );
}

export { DayChart, Stat };
