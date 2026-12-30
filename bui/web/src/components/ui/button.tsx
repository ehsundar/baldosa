import * as React from 'react';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from '../../lib/utils';
import { Slot } from 'radix-ui';

const buttonVariants = cva(
  "inline-flex shrink-0 cursor-pointer items-center justify-center gap-2 rounded-button font-semibold whitespace-nowrap focus-ring transition-[color,background-color,scale] duration-120 ease-out active:scale-98 motion-reduce:active:scale-100 disabled:pointer-events-none disabled:text-disabled-foreground aria-busy:text-secondary-foreground aria-invalid:border aria-invalid:border-destructive [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-5",
  {
    variants: {
      variant: {
        default:
          'bg-primary text-primary-foreground hover:bg-primary-hover active:bg-primary-pressed disabled:bg-secondary',
        destructive:
          'border border-destructive/45 text-destructive hover:bg-destructive/12 disabled:border-transparent disabled:bg-secondary',
        outline: 'border border-input hover:bg-secondary',
        secondary:
          'bg-secondary text-secondary-foreground hover:bg-secondary-hover active:bg-secondary-pressed',
        quiet: 'text-brand hover:bg-secondary',
        ghost: 'hover:bg-secondary',
        link: 'text-brand underline-offset-4 hover:underline',
      },
      size: {
        default: 'min-h-11 px-4 text-[0.9375rem]',
        xs: "h-6 gap-1 rounded-md px-2 text-xs has-[>svg]:px-1.5 [&_svg:not([class*='size-'])]:size-3",
        sm: "h-9 gap-1.5 rounded-lg px-3 text-small has-[>svg]:px-2.5 pointer-coarse:h-11 [&_svg:not([class*='size-'])]:size-4",
        // A screen's own buttons.
        lg: 'min-h-13 gap-2.5 px-5 text-body',
        icon: 'size-11',
        'icon-xs': "size-6 rounded-md [&_svg:not([class*='size-'])]:size-3",
        'icon-sm': "size-8 rounded-md [&_svg:not([class*='size-'])]:size-4",
      },
    },
    defaultVariants: {
      variant: 'default',
      size: 'default',
    },
  },
);

function Button({
  className,
  variant = 'default',
  size = 'default',
  asChild = false,
  ...props
}: React.ComponentProps<'button'> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean;
  }) {
  const Comp = asChild ? Slot.Root : 'button';

  return (
    <Comp
      data-slot="button"
      data-variant={variant}
      data-size={size}
      className={cn(buttonVariants({ variant, size, className }))}
      {...props}
    />
  );
}

export { Button, buttonVariants };
