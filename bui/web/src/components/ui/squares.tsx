/**
 * Squares that stand for something (bui/docs/design-system.md, "Squares"): a day, a person, one per cent. They
 * stand still, unlike `Progress`, and are never in one card with it.
 */
import * as React from 'react';
import { cn } from '../../lib/utils';

type Lit = 'off' | 'on' | 'new';

const LIT: Readonly<Record<Lit, string>> = {
  off: 'bg-secondary',
  on: 'bg-brand',
  new: 'bg-primary shadow-[0_0_10px_rgb(227_196_126/50%)]',
};

/** Days light one after another when more are chosen. */
const NEXT_DAY_MS = 12;

/**
 * One coin, one day, one square: gold is lit, dark is spent, and bright gold is what `added` coins buy.
 * `line` is the small one in a card: a line of 30, full when more are left.
 */
function DaySquares({
  left,
  added = 0,
  total = 30,
  line = false,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & {
  left: number;
  added?: number;
  total?: number;
  line?: boolean;
}) {
  const days = Math.max(0, left) + Math.max(0, added);
  const count = line ? 30 : Math.max(total, days);
  return (
    <div
      role="img"
      aria-label={days > total ? `${days} days` : `${days} of ${total} days`}
      data-slot="day-squares"
      className={cn('grid', line ? 'gap-0.75' : 'gap-1.5', className)}
      style={{ gridTemplateColumns: `repeat(${line ? 30 : 15}, minmax(0, 1fr))` }}
      {...props}
    >
      {Array.from({ length: count }, (_, i) => {
        const lit: Lit = i < left ? 'on' : i < days ? 'new' : 'off';
        return (
          <span
            key={i}
            data-lit={lit}
            className={cn(
              'aspect-square rounded-square transition-colors ease-out motion-reduce:transition-none',
              LIT[lit],
            )}
            style={lit === 'new' ? { transitionDelay: `${(i - left) * NEXT_DAY_MS}ms` } : undefined}
          />
        );
      })}
    </div>
  );
}

/** Some out of a few (up to 20): one square is one person or tile. Say what in words beside it. */
function OutOf({
  value,
  of,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & { value: number; of: number }) {
  return (
    <div
      role="img"
      aria-label={`${value} of ${of}`}
      data-slot="out-of"
      className={cn('flex flex-wrap gap-1.25', className)}
      {...props}
    >
      {Array.from({ length: of }, (_, i) => (
        <span
          key={i}
          data-lit={i < value ? 'on' : 'off'}
          className={cn('size-5.5 rounded-square', LIT[i < value ? 'on' : 'off'])}
        />
      ))}
    </div>
  );
}

/** Part of a whole: always 100 squares, 1 % each. Something is never drawn as nothing, nor nearly all as all. */
function PartOfWhole({
  value,
  of,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & { value: number; of: number }) {
  const percent = percentOf(value, of);
  return (
    <div
      role="img"
      aria-label={`${percent}%`}
      data-slot="part-of-whole"
      className={cn('grid w-33 shrink-0 grid-cols-10 gap-0.75', className)}
      {...props}
    >
      {Array.from({ length: 100 }, (_, i) => (
        <span
          key={i}
          data-lit={i < percent ? 'on' : 'off'}
          className={cn('aspect-square rounded-square', LIT[i < percent ? 'on' : 'off'])}
        />
      ))}
    </div>
  );
}

/** `value` of `of` as whole per cents; 0 and 100 only when it is none or all of them. */
export function percentOf(value: number, of: number): number {
  if (of <= 0 || value <= 0) return 0;
  if (value >= of) return 100;
  return Math.min(99, Math.max(1, Math.round((value / of) * 100)));
}

export { DaySquares, OutOf, PartOfWhole };
