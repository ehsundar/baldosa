/**
 * BUI's semantic tokens (bui/docs/server-driven-ui.md §7) mapped onto shadcn/Tailwind classes, in one
 * place (bui/docs/design-system.md). Class names are written out in full so Tailwind finds them.
 */
import type { TEXT_STYLES, TEXT_TONES, TONES, BUTTON_STYLES } from '../protocol/types';

type TextStyle = (typeof TEXT_STYLES)[number];
type TextTone = (typeof TEXT_TONES)[number];
type Tone = (typeof TONES)[number];
type ButtonStyle = (typeof BUTTON_STYLES)[number];

const TEXT_STYLE: Readonly<Record<TextStyle, string>> = {
  title: 'font-display text-moment font-semibold text-balance',
  headline: 'text-title font-semibold',
  body: 'text-body',
  callout: 'text-body font-medium',
  caption: 'text-small',
  mono: 'font-mono text-small',
};

/** A `title` with a digit in it: the display face's 0 and 1 read as an "o" and an "I". */
const TITLE_WITH_DIGITS = 'text-title font-semibold tabular-nums';

/** The classes for `text` in a text style. */
export function textStyle(style: TextStyle, text: string): string {
  return style === 'title' && /\p{Nd}/u.test(text) ? TITLE_WITH_DIGITS : TEXT_STYLE[style];
}

export const TEXT_TONE: Readonly<Record<TextTone, string>> = {
  default: '',
  secondary: 'text-muted-foreground',
  positive: 'text-success',
  warning: 'text-destructive',
  danger: 'text-destructive',
};

interface BadgeProps {
  variant: 'secondary' | 'gold' | 'destructive';
  className?: string;
}

/** Tones without a colour of their own for words have a small square: people tell their labels apart by it. */
const MARK = 'before:size-2 before:shrink-0 before:rounded-square before:content-[""]';

export const BADGE_TONE: Readonly<Record<Tone, BadgeProps>> = {
  neutral: { variant: 'secondary' },
  info: { variant: 'secondary', className: `${MARK} before:bg-info` },
  positive: { variant: 'gold' },
  warning: { variant: 'secondary', className: `${MARK} before:bg-warning` },
  danger: { variant: 'destructive' },
};

/** Notes in a page: rose for a problem, gold for good news, else quiet. */
export const ALERT_TONE: Readonly<Record<Tone, 'default' | 'gold' | 'destructive'>> = {
  neutral: 'default',
  info: 'default',
  positive: 'gold',
  warning: 'destructive',
  danger: 'destructive',
};

/** The filled part of a `progress`, as a text colour (its shapes draw in `currentColor`). */
export const PROGRESS_TONE: Readonly<Record<Tone | 'accent', string>> = {
  accent: 'text-success',
  neutral: 'text-muted-foreground',
  info: 'text-muted-foreground',
  positive: 'text-success',
  warning: 'text-destructive',
  danger: 'text-destructive',
};

/** BUI button styles → shadcn Button variants. */
export const BUTTON_VARIANT: Readonly<
  Record<ButtonStyle, 'default' | 'secondary' | 'destructive' | 'quiet'>
> = {
  primary: 'default',
  secondary: 'secondary',
  destructive: 'destructive',
  plain: 'quiet',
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
