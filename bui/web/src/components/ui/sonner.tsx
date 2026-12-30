import { Toaster as Sonner, type ToasterProps } from 'sonner';
import { BuiIcon } from '../../render/icons';
import { Loading } from './loading';

const Toaster = ({ ...props }: ToasterProps) => {
  // At the top: at the bottom they would lie over a screen's main button, on phones for seconds.
  return (
    <Sonner
      theme="dark"
      position="top-center"
      // Below the status bar of an installed app.
      offset={{ top: 'calc(1.5rem + env(safe-area-inset-top))' }}
      mobileOffset={{ top: 'calc(1rem + env(safe-area-inset-top))' }}
      className="toaster group"
      icons={{
        success: <BuiIcon icon="check" />,
        info: <BuiIcon icon="info" />,
        warning: <BuiIcon icon="warning" />,
        error: <BuiIcon icon="warning" />,
        loading: <Loading className="text-current" />,
      }}
      toastOptions={{
        classNames: {
          toast:
            'min-h-13! gap-3! rounded-message! border-0! bg-foreground! px-4! py-3! font-sans! text-background! [--icon-lit:currentColor]',
          title: 'text-[0.9375rem]! leading-snug! font-medium!',
          icon: 'm-0! size-5.5! [&_svg]:size-5.5',
          actionButton:
            'h-auto! bg-transparent! p-0! text-[0.9375rem]! font-semibold! text-background! underline underline-offset-3',
        },
      }}
      {...props}
    />
  );
};

export { Toaster };
