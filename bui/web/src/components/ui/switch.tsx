import * as React from 'react';
import { cn } from '../../lib/utils';
import { Switch as SwitchPrimitive } from 'radix-ui';

function Switch({
  className,
  size = 'default',
  ...props
}: React.ComponentProps<typeof SwitchPrimitive.Root> & {
  size?: 'sm' | 'default';
}) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      data-size={size}
      className={cn(
        'peer group/switch inline-flex shrink-0 items-center relative rounded-md p-0.75 focus-ring transition-colors after:absolute after:-inset-y-1.75 after:inset-x-0 disabled:cursor-not-allowed disabled:opacity-50 data-[size=default]:h-7.5 data-[size=default]:w-13 data-[size=sm]:h-5.5 data-[size=sm]:w-9 data-[state=checked]:bg-primary data-[state=unchecked]:bg-input',
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className={cn(
          'pointer-events-none block transition-transform group-data-[size=default]/switch:size-6 group-data-[size=default]/switch:rounded-[7px] group-data-[size=sm]/switch:size-4 group-data-[size=sm]/switch:rounded-[5px] data-[state=checked]:bg-primary-foreground data-[state=unchecked]:translate-x-0 data-[state=unchecked]:bg-foreground group-data-[size=default]/switch:data-[state=checked]:translate-x-5.5 group-data-[size=sm]/switch:data-[state=checked]:translate-x-3.5',
        )}
      />
    </SwitchPrimitive.Root>
  );
}

export { Switch };
