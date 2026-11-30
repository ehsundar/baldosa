/**
 * What a BUI renderer needs from its surroundings: the shell implements it with real navigation,
 * networking, the wall and auth; tests and the gallery implement it with fakes.
 */
import type { TemplateResult } from 'lit';
import type { GridZoom, Presentation } from '../gen/bui';
import type {
  Action,
  ActionResult,
  Banner,
  Confirm,
  FormValue,
  NativeComponent,
  Screen,
  Theme,
  Toast,
} from './types';

export interface BuiHost {
  /** Fetch and show the screen for `route` (`navigate`). */
  navigate(route: string, presentation: Presentation | null): Promise<void>;
  /** Close the current sheet / pop the pushed screen (`dismiss`). */
  dismiss(): void;
  /** Swap `from` in place for `to` (`ActionResult.replace`). */
  replace(from: Screen, to: Screen): void;
  /** A screen for `route`, without showing it (pagination). */
  fetchScreen(route: string): Promise<Screen>;
  /** `POST /v1/ui/actions/{actionId}`. `fromRoute` is the route of the screen that sent it. */
  postAction(
    actionId: string,
    body: Record<string, FormValue>,
    idempotencyKey: string,
    fromRoute: string,
  ): Promise<ActionResult>;
  /** Open an allow-listed URL (already confirmed when needed). */
  openUrl(url: string): void;
  share(url: string, text: string | null): Promise<void>;
  /** Puts `text` on the clipboard; false when the browser refused. */
  copy(text: string): Promise<boolean>;
  toast(toast: Toast): void;
  /** Re-fetch visible screens and grid chunks depending on `keys` (exact match). */
  invalidate(keys: readonly string[]): void;
  /** Chunk versions just published (`chunk:{cx},{cy}` → version). */
  published(versions: Readonly<Record<string, number>>): void;
  gridFocus(x: number, y: number, zoom: GridZoom | null): void;
  /** Start the native sign-in flow; run `then` after success. */
  signIn(then: Action | null): void;
  signOut(): Promise<void>;
  confirm(confirm: Confirm): Promise<boolean>;
}

/** Renders a native island; `null` means "not available here" (the fallback is shown). */
export type IslandRenderer = (node: NativeComponent, ctx: RenderContext) => TemplateResult | null;

export interface RenderContext {
  readonly host: BuiHost;
  readonly theme: Theme;
  /** Implemented islands by name (also sent as `Baldosa-Islands`). */
  readonly islands: ReadonlyMap<string, IslandRenderer>;
}

/** The part of `<bui-screen>` the action runner talks to. */
export interface ScreenScope {
  readonly screen: Screen;
  /** The form with this `id` on the screen. */
  findForm(id: string): FormScope | null;
  /** Shows a banner at the top of `form`, or of the screen body. */
  showBanner(banner: Banner | null, form: FormScope | null): void;
}

/** The part of `<bui-form>` the action runner talks to. */
export interface FormScope {
  readonly formId: string;
  /** Client-side declarative checks; shows errors, focuses the first and returns false if any. */
  validate(): boolean;
  values(): Record<string, FormValue>;
  /** Shows server field errors; returns the messages for names not in the form. */
  showFieldErrors(errors: Readonly<Record<string, string>>): string[];
  clearErrors(): void;
  setBusy(busy: boolean): void;
}
