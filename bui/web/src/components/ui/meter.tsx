import * as React from 'react';
import { cn } from '../../lib/utils';

const COLUMNS = 21;

/** How high each column stands when it is full, 0 to 1: highest in the middle, with some unevenness. */
export const METER_SHAPE: readonly number[] = Array.from({ length: COLUMNS }, (_, i) => {
  const fromMiddle = Math.abs(i - (COLUMNS - 1) / 2) / ((COLUMNS + 1) / 2);
  const hill = Math.cos((fromMiddle * Math.PI) / 2);
  return hill * (i % 2 === 0 ? 1 : 0.7);
});

/** How strong something is right now, such as a voice: columns that rise together. */
function Meter({
  value,
  max = 100,
  label,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & {
  value: number;
  max?: number;
  /** The accessible name. */
  label: string;
}) {
  const most = Math.max(1, max);
  const now = Math.min(most, Math.max(0, value));
  return (
    <div
      role="meter"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={most}
      aria-valuenow={now}
      data-slot="meter"
      className={cn('flex h-16 items-center justify-center gap-1', className)}
      {...props}
    >
      {METER_SHAPE.map((full, i) => (
        <span
          key={i}
          data-column=""
          className="w-1.5 rounded-full bg-current transition-[height] duration-100 motion-reduce:transition-none"
          // Never quite nothing: a silent meter is a row of dots.
          style={{ height: `${Math.max(9, full * (now / most) * 100).toFixed(1)}%` }}
        />
      ))}
    </div>
  );
}

export { Meter };
