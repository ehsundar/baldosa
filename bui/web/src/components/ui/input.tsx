import * as React from 'react';
import { cn } from '../../lib/utils';

function Input({ className, type, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        // 16 px at least: an iPhone zooms into a field with smaller text.
        'field-edge h-13 w-full min-w-0 rounded-field bg-field px-3.5 text-base selection:bg-primary selection:text-primary-foreground file:inline-flex file:h-full file:border-0 file:bg-transparent file:text-small file:font-semibold file:text-foreground placeholder:text-disabled-foreground disabled:cursor-not-allowed disabled:text-disabled-foreground',
        className,
      )}
      {...props}
    />
  );
}

export { Input };
