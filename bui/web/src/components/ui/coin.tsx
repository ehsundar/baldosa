import * as React from 'react';
import { cn } from '../../lib/utils';

/** The solid coin with its square hole, beside a balance, where the outlined icon is too faint. */
function Coin({ className, ...props }: Omit<React.ComponentProps<'svg'>, 'children'>) {
  return (
    <svg
      viewBox="0 0 20 20"
      aria-hidden="true"
      data-slot="coin"
      className={cn('size-5 shrink-0 text-success', className)}
      {...props}
    >
      <path
        fill="currentColor"
        fillRule="evenodd"
        d="M10 1a9 9 0 1 1 0 18a9 9 0 1 1 0-18ZM8.2 6.9A1.3 1.3 0 0 0 6.9 8.2V11.8A1.3 1.3 0 0 0 8.2 13.1H11.8A1.3 1.3 0 0 0 13.1 11.8V8.2A1.3 1.3 0 0 0 11.8 6.9Z"
      />
    </svg>
  );
}

export { Coin };
