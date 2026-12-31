/**
 * Aliases over the generated BUI types (`src/gen/bui.ts`, from `bui/contracts/bui.schema.json`) and the
 * protocol constants this client implements (bui/docs/server-driven-ui.md).
 */
import type {
  Action,
  ActionResult,
  Banner,
  Component,
  FormValue,
  Presentation,
  Screen,
  Theme,
  Toast,
} from '../gen/bui';

export type {
  Action,
  ActionResult,
  Banner,
  Component,
  FormValue,
  Presentation,
  Screen,
  Theme,
  Toast,
};

/** Highest BUI version this client implements (`Baldosa-UI` header, §9). */
export const BUI_VERSION = '1.9';

export type ComponentType = Component['type'];
export type ComponentOf<T extends ComponentType> = Extract<Component, { type: T }>;
export type ActionType = Action['type'];
export type ActionOf<T extends ActionType> = Extract<Action, { type: T }>;
export type NativeComponent = ComponentOf<'native'>;
export type ResultStatus = ActionResult['status'];
export type Confirm = NonNullable<ComponentOf<'button'>['confirm']>;
export type Tone = Banner['tone'];
export type RowData = Omit<ComponentOf<'row'>, 'type'>;

/** Every component type of BUI 1.0; anything else is unknown and renders its fallback (§9). */
export const COMPONENT_TYPES: ReadonlySet<string> = new Set<ComponentType>([
  'vstack',
  'hstack',
  'section',
  'list',
  'row',
  'spacer',
  'divider',
  'card',
  'text',
  'rich_text',
  'image',
  'badge',
  'avatar',
  'key_value',
  'coin_amount',
  'colour_swatch',
  'empty_state',
  'banner',
  'text_field',
  'text_area',
  'choice',
  'toggle',
  'stepper',
  'hidden',
  'button',
  'icon_button',
  'link',
  'form',
  'menu',
  'embed',
  'progress',
  'squares',
  'stats',
  'day_chart',
  'pictures',
  'meter',
  'transcript',
  'native',
]);

/** Every action type of BUI 1.0; anything else runs its `fallback` or shows a notice (§9). */
export const ACTION_TYPES: ReadonlySet<string> = new Set<ActionType>([
  'navigate',
  'dismiss',
  'submit',
  'call',
  'open_url',
  'share',
  'copy',
  'refresh',
  'grid_focus',
  'sign_in',
  'sign_out',
  'print',
]);

export const RESULT_STATUSES: ReadonlySet<string> = new Set<ResultStatus>([
  'ok',
  'invalid',
  'error',
  'replace',
]);

/** Client-owned copy for the §9 fallbacks (the only strings the client owns besides chrome). */
export const UPDATE_TO_SEE = 'Update the app to see this.';
export const UPDATE_TO_USE = 'Update the app to use this.';
export const GENERIC_ERROR = 'Something went wrong. Please try again.';

export function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

/** An enum prop: the value if this client knows it, else the prop's default (§9 rule 3). */
export function enumOr<T extends string>(value: unknown, allowed: readonly T[], fallback: T): T {
  return typeof value === 'string' && (allowed as readonly string[]).includes(value)
    ? (value as T)
    : fallback;
}

export const TONES = ['neutral', 'info', 'positive', 'warning', 'danger'] as const;
export const TEXT_TONES = ['default', 'secondary', 'positive', 'warning', 'danger'] as const;
export const TEXT_STYLES = ['title', 'headline', 'body', 'callout', 'caption', 'mono'] as const;
export const SPACINGS = ['none', 'xs', 's', 'm', 'l', 'xl'] as const;
export const ALIGNS = ['start', 'centre', 'end'] as const;
export const BUTTON_STYLES = ['primary', 'secondary', 'destructive', 'plain'] as const;
export const PRESENTATIONS = ['push', 'sheet', 'full_screen', 'replace', 'root'] as const;

/** A screen document (as opposed to an `ActionResult` or a `Theme`). */
export function isScreen(doc: unknown): doc is Screen {
  return (
    isObject(doc) &&
    typeof doc.bui === 'string' &&
    typeof doc.id === 'string' &&
    typeof doc.route === 'string' &&
    typeof doc.presentation === 'string'
  );
}

export function isTheme(doc: unknown): doc is Theme {
  return (
    isObject(doc) &&
    typeof doc.version === 'number' &&
    typeof doc.accent === 'string' &&
    isObject(doc.coin)
  );
}

/** An `ActionResult`-shaped object (any `status`, known or not). */
export function isActionResult(doc: unknown): doc is ActionResult {
  return isObject(doc) && typeof doc.status === 'string';
}

/** A string prop of an untrusted document (anything else renders as empty). */
export function str(v: unknown): string {
  return typeof v === 'string' ? v : '';
}

/** A number prop of an untrusted document (anything else is 0). */
export function num(v: unknown): number {
  return typeof v === 'number' && Number.isFinite(v) ? v : 0;
}

/** Used when an app serves no theme: neutral coin words, the default brand. */
export const DEFAULT_THEME: Theme = {
  bui: BUI_VERSION,
  version: 0,
  accent: '#7A5F24',
  accent_dark: '#D4B26A',
  corner_radius_dp: 10,
  coin: { symbol: '¢', name_singular: 'coin', name_plural: 'coins' },
};
