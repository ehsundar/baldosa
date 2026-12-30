/**
 * How far along something is, when that is known: squares that light from left to right, the newest one
 * filling (bui/docs/design-system.md, "Progress, waiting, loading"). It shows the real amount: whoever draws
 * a job that starts again keeps the highest one, so that it never goes back.
 */
import * as React from 'react';
import { cn } from '../../lib/utils';

/** A square is 5 %. */
const SQUARES = 20;

/** The lit part is in the text's colour: `text-destructive` when it has stopped. */
function Progress({
  value,
  max = 100,
  squares = SQUARES,
  className,
  ...props
}: Omit<React.ComponentProps<'div'>, 'children'> & {
  value: number;
  max?: number;
  /** Fewer where it is small, such as 5 on a picture. */
  squares?: number;
}) {
  const top = max > 0 ? max : 1;
  const now = Math.min(top, Math.max(0, value));
  const lit = (now / top) * squares;
  return (
    <div
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={top}
      aria-valuenow={now}
      data-slot="progress"
      className={cn('grid w-full gap-1 text-success', className)}
      style={{ gridTemplateColumns: `repeat(${squares}, minmax(0, 1fr))` }}
      {...props}
    >
      {Array.from({ length: squares }, (_, i) => {
        const part = Math.min(1, Math.max(0, lit - i));
        return (
          <span
            key={i}
            data-lit={part}
            className="relative aspect-square overflow-hidden rounded-square bg-secondary"
          >
            {part > 0 && (
              <span
                className="absolute inset-y-0 left-0 bg-current"
                style={{ width: `${part * 100}%` }}
              />
            )}
          </span>
        );
      })}
    </div>
  );
}

export { Progress };
