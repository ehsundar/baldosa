import * as React from 'react';
import { useSheetDrag } from '../../hooks/use-sheet-drag';
import { cn } from '../../lib/utils';
import { XIcon } from 'lucide-react';
import { Dialog as SheetPrimitive } from 'radix-ui';

export type SheetSide = 'top' | 'right' | 'bottom' | 'left';

/**
 * How every sheet comes and goes: it slides in from its side and out again, by `data-state` (`open`,
 * `closed`). Also for sheets that are not made with `SheetContent` (Baldosa's panel over the wall).
 */
export function sheetMotion(side: SheetSide): string {
  return cn(
    'ease-[cubic-bezier(0.32,0.72,0,1)] data-[state=closed]:animate-out data-[state=closed]:duration-200 data-[state=closed]:fill-mode-forwards data-[state=open]:animate-in data-[state=open]:duration-400 motion-reduce:animate-none!',
    side === 'right' &&
      'data-[state=closed]:slide-out-to-right data-[state=open]:slide-in-from-right',
    side === 'left' && 'data-[state=closed]:slide-out-to-left data-[state=open]:slide-in-from-left',
    side === 'top' && 'data-[state=closed]:slide-out-to-top data-[state=open]:slide-in-from-top',
    // Its colour goes on below it: under Safari's bar on an iPhone, and while it is pulled up too far.
    side === 'bottom' &&
      'shadow-[0_8rem_0_var(--background)] data-[state=closed]:slide-out-to-bottom data-[state=open]:slide-in-from-bottom',
  );
}

/**
 * The bar at the top of a bottom sheet, to pull it by. It lies over the content's sticky header
 * (`data-sheet-scroll` in styles.css), so that both read as one bar.
 */
export function SheetGrabber({ className, ...props }: React.ComponentProps<'button'>) {
  const bar = <span className="h-1.5 w-10 rounded-full bg-muted-foreground/40" />;
  const place = cn(
    'absolute inset-x-0 top-0 z-20 flex h-6 cursor-grab touch-none items-center justify-center outline-none focus-visible:[&>span]:bg-ring',
    className,
  );
  return props.onClick ? (
    <button type="button" data-sheet-bar="" className={place} {...props}>
      {bar}
    </button>
  ) : (
    <div data-sheet-bar="" aria-hidden="true" className={place}>
      {bar}
    </div>
  );
}

function Sheet({ ...props }: React.ComponentProps<typeof SheetPrimitive.Root>) {
  return <SheetPrimitive.Root data-slot="sheet" {...props} />;
}

function SheetTrigger({ ...props }: React.ComponentProps<typeof SheetPrimitive.Trigger>) {
  return <SheetPrimitive.Trigger data-slot="sheet-trigger" {...props} />;
}

function SheetClose({ ...props }: React.ComponentProps<typeof SheetPrimitive.Close>) {
  return <SheetPrimitive.Close data-slot="sheet-close" {...props} />;
}

function SheetPortal({ ...props }: React.ComponentProps<typeof SheetPrimitive.Portal>) {
  return <SheetPrimitive.Portal data-slot="sheet-portal" {...props} />;
}

function SheetOverlay({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Overlay>) {
  return (
    <SheetPrimitive.Overlay
      data-slot="sheet-overlay"
      className={cn(
        'fixed inset-0 z-50 bg-black/50 data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:animate-in data-[state=open]:fade-in-0',
        className,
      )}
      {...props}
    />
  );
}

function SheetContent({
  className,
  children,
  side = 'right',
  showCloseButton = true,
  onPullClose,
  ...props
}: Omit<React.ComponentProps<typeof SheetPrimitive.Content>, 'ref'> & {
  side?: SheetSide;
  showCloseButton?: boolean;
  /** Makes a bottom sheet one that can be pulled down to close it; its content scrolls in a `data-sheet-scroll`. */
  onPullClose?: () => void;
}) {
  const [sheet, setSheet] = React.useState<HTMLDivElement | null>(null);
  const pulls = side === 'bottom' && onPullClose !== undefined;
  useSheetDrag(
    sheet,
    pulls
      ? {
          stops: (el) => [el.offsetHeight],
          onSettle: (index) => {
            if (index < 0) onPullClose();
          },
        }
      : null,
  );
  return (
    <SheetPortal>
      <SheetOverlay />
      <SheetPrimitive.Content
        data-slot="sheet-content"
        className={cn(
          'fixed z-50 flex flex-col gap-4 bg-background shadow-lg',
          sheetMotion(side),
          side === 'right' && 'inset-y-0 right-0 h-full w-3/4 border-l sm:max-w-sm',
          side === 'left' && 'inset-y-0 left-0 h-full w-3/4 border-r sm:max-w-sm',
          side === 'top' && 'inset-x-0 top-0 h-auto border-b',
          side === 'bottom' && 'inset-x-0 bottom-0 h-auto rounded-t-xl border-t',
          className,
        )}
        {...props}
        ref={setSheet}
      >
        {pulls && <SheetGrabber />}
        {children}
        {showCloseButton && (
          <SheetPrimitive.Close className="absolute top-4 right-4 rounded-xs opacity-70 ring-offset-background transition-opacity hover:opacity-100 focus:ring-2 focus:ring-ring focus:ring-offset-2 focus:outline-hidden disabled:pointer-events-none data-[state=open]:bg-secondary">
            <XIcon className="size-4" />
            <span className="sr-only">Close</span>
          </SheetPrimitive.Close>
        )}
      </SheetPrimitive.Content>
    </SheetPortal>
  );
}

function SheetHeader({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="sheet-header"
      className={cn('flex flex-col gap-1.5 p-4', className)}
      {...props}
    />
  );
}

function SheetFooter({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="sheet-footer"
      className={cn('mt-auto flex flex-col gap-2 p-4', className)}
      {...props}
    />
  );
}

function SheetTitle({ className, ...props }: React.ComponentProps<typeof SheetPrimitive.Title>) {
  return (
    <SheetPrimitive.Title
      data-slot="sheet-title"
      className={cn('font-semibold text-foreground', className)}
      {...props}
    />
  );
}

function SheetDescription({
  className,
  ...props
}: React.ComponentProps<typeof SheetPrimitive.Description>) {
  return (
    <SheetPrimitive.Description
      data-slot="sheet-description"
      className={cn('text-sm text-muted-foreground', className)}
      {...props}
    />
  );
}

export {
  Sheet,
  SheetTrigger,
  SheetClose,
  SheetContent,
  SheetHeader,
  SheetFooter,
  SheetTitle,
  SheetDescription,
};
