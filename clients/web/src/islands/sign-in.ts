/**
 * `sign_in` island (docs/12-server-driven-ui.md §4.2, docs/07-auth.md §2): the Google Identity
 * Services button, posting the ID token to `POST /v1/auth/google`. The nonce passed to GIS comes from
 * `POST /v1/auth/nonce`: single use and short-lived, so the island fetches a fresh one after every
 * attempt and shortly before the current one expires. When the
 * server enables dev auth (`/v1/config` `features.dev_auth`), a dev sign-in form posting to
 * `POST /v1/auth/dev` is shown as well. On success the island runs its `then` action; the shell
 * re-fetches visible screens when the auth state changes.
 */
import { LitElement, html, nothing } from 'lit';
import { buttonVariants } from '../ui';
import { emitAction } from '../bui/base';
import type { IslandRenderer } from '../bui/host';
import { isObject, type ComponentOf } from '../bui/types';
import type { AuthController } from '../shell/auth';

/** Google Identity Services client library. */
export const GIS_SCRIPT_URL = 'https://accounts.google.com/gsi/client';

interface GisCredentialResponse {
  readonly credential?: string;
}

interface GisId {
  initialize(options: {
    client_id: string;
    callback: (response: GisCredentialResponse) => void;
    nonce: string;
    ux_mode: 'popup';
    use_fedcm_for_button?: boolean;
  }): void;
  renderButton(parent: HTMLElement, options: Record<string, string | number>): void;
}

interface GisWindow {
  google?: { accounts?: { id?: GisId } };
}

let gisLoading: Promise<GisId> | null = null;

/** Re-arm with a fresh nonce this long before the current one expires. */
const NONCE_REFRESH_MARGIN_MS = 30_000;
/** Never re-arm more often than this (a clock far off from the server's). */
const NONCE_REFRESH_MIN_MS = 5_000;

/** Loads the GIS script once (a `<script src>`; never inline code). */
export function loadGis(doc: Document = document): Promise<GisId> {
  const ready = (): GisId | undefined => (window as GisWindow).google?.accounts?.id;
  const existing = ready();
  if (existing) return Promise.resolve(existing);
  gisLoading ??= new Promise<GisId>((resolve, reject) => {
    const script = doc.createElement('script');
    script.src = GIS_SCRIPT_URL;
    script.async = true;
    script.onload = () => {
      const id = ready();
      if (id) resolve(id);
      else reject(new Error('Google Identity Services did not initialise.'));
    };
    script.onerror = () => {
      gisLoading = null;
      reject(new Error('Google Identity Services could not be loaded.'));
    };
    doc.head.append(script);
  });
  return gisLoading;
}

export interface SignInServices {
  readonly auth: AuthController;
  /** Web OAuth client id (`/v1/config` `auth.google_web_client_id`); `null` hides the Google button. */
  readonly googleClientId: string | null;
  /** `/v1/config` `features.dev_auth`. */
  readonly devAuth: boolean;
  /** Loads GIS (injected for tests). */
  readonly loadGis?: () => Promise<GisId>;
}

type SignInNode = Extract<ComponentOf<'native'>, { island: 'sign_in' }>;

export class BaldosaSignIn extends LitElement {
  static override properties = {
    node: { attribute: false },
    services: { attribute: false },
    status: { state: true },
    busy: { state: true },
  };

  declare node: SignInNode;
  declare services: SignInServices;
  declare status: string | null;
  declare busy: boolean;
  private rendered = false;
  private gis: GisId | null = null;
  private nonceTimer: ReturnType<typeof setTimeout> | null = null;

  constructor() {
    super();
    this.status = null;
    this.busy = false;
  }

  /** Light DOM, styled by the enclosing `<bui-screen>`, so actions reach it. */
  protected override createRenderRoot(): HTMLElement {
    return this;
  }

  private get providers(): string[] {
    const p: unknown = this.node.props.providers;
    return Array.isArray(p) ? p.filter((x): x is string => typeof x === 'string') : [];
  }

  protected override firstUpdated(): void {
    if (this.providers.includes('google') && this.services.googleClientId) void this.mountGoogle();
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    if (this.nonceTimer !== null) clearTimeout(this.nonceTimer);
    this.nonceTimer = null;
  }

  private async mountGoogle(): Promise<void> {
    const clientId = this.services.googleClientId;
    const target = this.querySelector<HTMLElement>('.gis-button');
    if (!clientId || !target || this.rendered) return;
    try {
      this.gis = await (this.services.loadGis ?? loadGis)();
      await this.armGoogle();
      this.rendered = true;
    } catch (err) {
      console.warn('baldosa: Google sign-in unavailable', err);
      this.status = 'Google sign-in could not be loaded. Check your connection and try again.';
    }
  }

  /**
   * Fetches a fresh server nonce and (re)initialises GIS with it, re-rendering the button so the next
   * click uses it. Nonces are single use, so this runs again after every attempt and before expiry.
   */
  private async armGoogle(): Promise<void> {
    const gis = this.gis;
    const clientId = this.services.googleClientId;
    const target = this.querySelector<HTMLElement>('.gis-button');
    if (!gis || !clientId || !target) return;
    const { nonce, expires_at } = await this.services.auth.signInNonce();
    gis.initialize({
      client_id: clientId,
      nonce,
      ux_mode: 'popup',
      use_fedcm_for_button: true,
      callback: (response) => {
        if (response.credential) void this.completeGoogle(response.credential, nonce);
      },
    });
    target.replaceChildren();
    gis.renderButton(target, {
      type: 'standard',
      theme: 'outline',
      size: 'large',
      text: 'signin_with',
      shape: 'pill',
    });
    if (this.nonceTimer !== null) clearTimeout(this.nonceTimer);
    const left = Date.parse(expires_at) - Date.now() - NONCE_REFRESH_MARGIN_MS;
    this.nonceTimer = setTimeout(
      () => void this.rearm(),
      Number.isFinite(left) ? Math.max(left, NONCE_REFRESH_MIN_MS) : NONCE_REFRESH_MIN_MS,
    );
  }

  private async rearm(): Promise<void> {
    if (!this.isConnected) return;
    try {
      await this.armGoogle();
    } catch (err) {
      console.warn('baldosa: refreshing the sign-in nonce failed', err);
      this.status = 'Google sign-in could not be loaded. Check your connection and try again.';
    }
  }

  private async completeGoogle(credential: string, nonce: string): Promise<void> {
    const ok = await this.complete(() => this.services.auth.signInWithGoogle(credential, nonce));
    // The nonce is spent (or was refused): the next attempt needs a fresh one.
    if (!ok) await this.rearm();
  }

  /** Runs a sign-in; `true` when it succeeded. */
  private async complete(signIn: () => Promise<unknown>): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    this.status = null;
    try {
      await signIn();
    } catch (err) {
      console.warn('baldosa: sign-in failed', err);
      this.status = 'Signing in did not work. Please try again.';
      return false;
    } finally {
      this.busy = false;
    }
    if (this.nonceTimer !== null) clearTimeout(this.nonceTimer);
    this.nonceTimer = null;
    const then: unknown = this.node.props.then;
    if (isObject(then)) await emitAction(this, then);
    return true;
  }

  private readonly onDevSubmit = (e: SubmitEvent): void => {
    e.preventDefault();
    const form = e.currentTarget as HTMLFormElement;
    const data = new FormData(form);
    const field = (name: string): string => {
      const v = data.get(name);
      return typeof v === 'string' ? v.trim() : '';
    };
    const email = field('email');
    const name = field('display_name');
    if (email === '') {
      this.status = 'Email is required.';
      return;
    }
    void this.complete(() => this.services.auth.signInDev(email, name));
  };

  override render() {
    const google = this.providers.includes('google');
    return html`<div class="sign-in stack v gap-m">
      ${
        google && this.services.googleClientId
          ? html`<div class="gis-button" aria-busy=${this.busy ? 'true' : 'false'}></div>`
          : google && !this.services.devAuth
            ? html`<p class="text tone-secondary">
                Google sign-in is not configured on this server.
              </p>`
            : nothing
      }
      ${
        this.services.devAuth
          ? html`<form
              class="form dev-sign-in"
              @submit=${this.onDevSubmit}
              aria-label="Developer sign-in"
            >
              <p class="text style-caption tone-warning">
                Development only: sign in without Google.
              </p>
              <div class="field">
                <label class="label" for="dev-email">Email</label>
                <input
                  class="input"
                  id="dev-email"
                  name="email"
                  type="email"
                  autocomplete="email"
                  required
                />
              </div>
              <div class="field">
                <label class="label" for="dev-name">Display name</label>
                <input
                  class="input"
                  id="dev-name"
                  name="display_name"
                  type="text"
                  autocomplete="name"
                />
              </div>
              <button type="submit" class=${buttonVariants()} ?disabled=${this.busy}>
                ${this.busy ? html`<span class="spinner" aria-hidden="true"></span>` : nothing}
                <span class="btn-label">Sign in (dev)</span>
              </button>
            </form>`
          : nothing
      }
      ${this.status ? html`<p class="field-error" role="alert">${this.status}</p>` : nothing}
    </div>`;
  }
}

if (!customElements.get('baldosa-sign-in')) customElements.define('baldosa-sign-in', BaldosaSignIn);

/** Island renderer for the registry. */
export function signInIsland(services: SignInServices): IslandRenderer {
  return (node) =>
    node.island === 'sign_in'
      ? html`<baldosa-sign-in .node=${node} .services=${services}></baldosa-sign-in>`
      : null;
}
