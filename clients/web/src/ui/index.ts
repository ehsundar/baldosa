/**
 * Baldosa UI — the web component library (docs/15-design-system.md).
 *
 * shadcn/ui's design language, rebuilt for Lit: each component is a CSS module plus, where it has
 * variants, a class builder in the style of `cva` (`buttonVariants`, `badgeVariants`). Markup is
 * plain semantic HTML in the light DOM of whoever renders it, so inputs stay real form controls and
 * ARIA relations work across elements. A shadow root adopts `ui` (tokens + every component) or just
 * the modules it needs.
 */
import { alert } from './alert';
import { badge } from './badge';
import { base } from './base';
import { button } from './button';
import { card } from './card';
import { choice } from './choice';
import { feedback, media } from './display';
import { dock } from './dock';
import { field } from './field';
import { list } from './list';
import { dialog, sheet, toast } from './overlay';
import { tokens } from './tokens';

export { badgeVariants } from './badge';
export { buttonVariants } from './button';
export { cn, variants, type VariantProps } from './cn';
export { tokens };

/** Every component's styles, without tokens. */
export const components = [
  base,
  button,
  badge,
  card,
  field,
  choice,
  list,
  alert,
  toast,
  dialog,
  sheet,
  feedback,
  media,
  dock,
];

/** Tokens plus every component: what a shadow root rendering arbitrary screens adopts. */
export const ui = [tokens, ...components];

/** The tones the server speaks (BUI `tone`), mapped onto component variants. */
export type Tone = 'neutral' | 'info' | 'positive' | 'warning' | 'danger';

/** Badge variant for a tone. */
export const BADGE_TONE = {
  neutral: 'secondary',
  info: 'info',
  positive: 'success',
  warning: 'warning',
  danger: 'destructive',
} as const satisfies Record<Tone, string>;

/** `alert-…` / `toast-…` class for a tone (`''` for neutral). */
export function toneClass(prefix: 'alert' | 'toast', tone: Tone): string {
  const suffix = TONE_SUFFIX[tone];
  return suffix === '' ? '' : `${prefix}-${suffix}`;
}

/** Icon name shown beside an alert or toast of each tone. */
export const TONE_ICON: Readonly<Record<Tone, string>> = {
  neutral: 'info',
  info: 'info',
  positive: 'check',
  warning: 'warning',
  danger: 'error',
};

const TONE_SUFFIX: Readonly<Record<Tone, string>> = {
  neutral: '',
  info: 'info',
  positive: 'success',
  warning: 'warning',
  danger: 'destructive',
};
