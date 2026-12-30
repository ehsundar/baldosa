import * as React from 'react';
import { cn } from '../../lib/utils';

function Textarea({ className, ...props }: React.ComponentProps<'textarea'>) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        'field-edge flex field-sizing-content min-h-13 w-full rounded-field bg-field px-3.5 py-3 text-base leading-(--leading-body) placeholder:text-disabled-foreground disabled:cursor-not-allowed disabled:text-disabled-foreground',
        className,
      )}
      {...props}
    />
  );
}

export { Textarea };
