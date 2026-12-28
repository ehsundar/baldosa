/**
 * BUI's semantic tokens (bui/docs/server-driven-ui.md §7) mapped onto shadcn/Tailwind classes, in one
 * place (bui/docs/design-system.md). Class names are written out in full so Tailwind finds them.
 */
import type { TEXT_STYLES, TEXT_TONES, TONES, BUTTON_STYLES } from '../protocol/types';

type TextStyle = (typeof TEXT_STYLES)[number];
type TextTone = (typeof TEXT_TONES)[number];
type Tone = (typeof TONES)[number];
type ButtonStyle = (typeof BUTTON_STYLES)[number];

export const TEXT_STYLE: Readonly<Record<TextStyle, string>> = {
  title: 'font-display text-display font-semibold lining-nums',
  headline: 'text-lg font-semibold tracking-tight',
  body: 'text-sm',
  callout: 'text-sm font-medium',
  caption: 'text-xs',
  mono: 'font-mono text-sm',
};

export const TEXT_TONE: Readonly<Record<TextTone, string>> = {
  default: '',
  secondary: 'text-muted-foreground',
  positive: 'text-success',
  warning: 'text-warning',
  danger: 'text-destructive',
};

interface BadgeProps {
  variant: 'default' | 'secondary' | 'destructive' | 'outline';
  className?: string;
}

export const BADGE_TONE: Readonly<Record<Tone, BadgeProps>> = {
  neutral: { variant: 'secondary' },
  info: { variant: 'outline', className: 'border-info/30 bg-info/10 text-info' },
  positive: { variant: 'outline', className: 'border-success/30 bg-success/10 text-success' },
  warning: { variant: 'outline', className: 'border-warning/30 bg-warning/10 text-warning' },
  danger: { variant: 'destructive' },
};

/** Alert colouring per tone (shadcn's Alert has only `default` and `destructive`). */
export const ALERT_TONE: Readonly<Record<Tone, string>> = {
  neutral: '',
  info: 'border-info/30 bg-info/5 text-info [&>svg]:text-info *:data-[slot=alert-description]:text-foreground/80',
  positive:
    'border-success/30 bg-success/5 text-success [&>svg]:text-success *:data-[slot=alert-description]:text-foreground/80',
  warning:
    'border-warning/30 bg-warning/5 text-warning [&>svg]:text-warning *:data-[slot=alert-description]:text-foreground/80',
  danger: 'border-destructive/30 bg-destructive/5',
};

/** The filled part of a `progress`, as a text colour (its shapes draw in `currentColor`). */
export const PROGRESS_TONE: Readonly<Record<Tone | 'accent', string>> = {
  accent: 'text-brand',
  neutral: 'text-muted-foreground',
  info: 'text-info',
  positive: 'text-success',
  warning: 'text-warning',
  danger: 'text-destructive',
};

/** BUI button styles → shadcn Button variants. */
export const BUTTON_VARIANT: Readonly<
  Record<ButtonStyle, 'default' | 'outline' | 'destructive' | 'ghost'>
> = {
  primary: 'default',
  secondary: 'outline',
  destructive: 'destructive',
  plain: 'ghost',
};

/** Toast tones → sonner's kinds. */
export const TOAST_KIND: Readonly<
  Record<Tone, 'message' | 'info' | 'success' | 'warning' | 'error'>
> = {
  neutral: 'message',
  info: 'info',
  positive: 'success',
  warning: 'warning',
  danger: 'error',
};
