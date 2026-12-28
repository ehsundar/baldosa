/**
 * What the renderer needs from the app around it. The shell (`src/shell`) implements `BuiHost`; tests and
 * the gallery use fakes. Scopes are how actions find the screen and form they came from.
 */
import type {
  Action,
  ActionResult,
  Banner,
  Confirm,
  FormValue,
  Presentation,
  Screen,
  Toast,
} from '../protocol/types';

export type { Presentation };

export interface BuiHost {
  navigate(route: string, presentation: Presentation | null): Promise<void>;
  dismiss(): void;
  /** Fetches a screen without showing it (list pagination). */
  fetchScreen(route: string): Promise<Screen>;
  /** A file of the app's API that only the signed-in person may have. */
  fetchFile(path: string): Promise<Blob>;
  /** Uploads a picture through the app's media API (`/v1/…`) and answers with its address. */
  uploadPicture?(endpoint: string, file: File): Promise<string>;
  postAction(
    actionId: string,
    body: Record<string, FormValue>,
    idempotencyKey: string,
    fromRoute: string,
  ): Promise<ActionResult>;
  /** Swaps `current` in place for `next` (`replace` results). */
  replace(current: Screen, next: Screen): void;
  invalidate(keys: readonly string[]): void;
  toast(toast: Toast): void;
  confirm(confirm: Confirm): Promise<boolean>;
  openUrl(url: string): void;
  share(url: string, text: string | null): Promise<void>;
  copy(text: string): Promise<boolean>;
  signIn(then: Action | null): void;
  /**
   * An action was refused because the session has ended. Shells whose `signIn` leaves the page at once ask
   * first here, so that a half-filled form is not lost. Default: `signIn(null)`.
   */
  sessionEnded?(): void;
  signOut(): Promise<void>;
  /**
   * An action type that belongs to one app (`grid_focus` today). Returns `false` when the app does not
   * handle it, and the client shows its "update the app" notice.
   */
  appAction(action: Action): boolean;
  /** `published` chunk versions of an `ok` result (Baldosa's wall). */
  published?(versions: Readonly<Record<string, number>>): void;
}

export interface FormScope {
  readonly id: string | null;
  values(): Record<string, FormValue>;
  /** Runs the declarative rules; shows errors and focuses the first errored field. */
  validate(): boolean;
  clearErrors(): void;
  /** Shows errors under matching inputs; returns the messages with no input on screen. */
  showFieldErrors(errors: Readonly<Record<string, string>>): string[];
  setBusy(busy: boolean): void;
  showBanner(banner: Banner | null): void;
  /** New values from the server for inputs by name; everything else stays as typed. */
  setValues(values: Readonly<Record<string, FormValue>>): void;
  /** Waits for what inputs still have to do (a last save); `false` when something is not saved. */
  settle(): Promise<boolean>;
  /** Whether an input has something to wait for. */
  readonly unsettled: boolean;
  /** Shows the document's values again (after a successful submit: quick add clears itself). */
  reset(): void;
}

export interface ScreenScope {
  readonly screen: Screen;
  findForm(id: string): FormScope | null;
  /** The forms on the screen with something to wait for before the person moves on. */
  unsettledForms(): readonly FormScope[];
  showBanner(banner: Banner | null): void;
}
