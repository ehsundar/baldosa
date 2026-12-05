/**
 * `sign_in` island (docs/12-server-driven-ui.md §4.2, docs/07-auth.md §2): sends the visitor to the
 * platform sign-in page (`/v1/config` `auth.sign_in_url`, served by the identity service on the same
 * origin), which offers the sign-in methods and comes back to `return_to`: the page they were on. The
 * identity service sets the platform session cookie; the gateway turns it into Baldosa's identity
 * headers, so the shell finds the user signed in when the page loads again.
 */
import { LitElement, html } from 'lit';
import { buttonVariants } from '../ui';
import type { IslandRenderer } from '../bui/host';
import type { ComponentOf } from '../bui/types';

export interface SignInServices {
  /** `/v1/config` `auth.sign_in_url`, e.g. `/auth/login?app=baldosa`. */
  readonly signInUrl: string;
  /** The browser path (with base and query) to come back to. */
  readonly returnTo: () => string;
  /** Leaves the page (injected for tests). */
  readonly navigate?: (url: string) => void;
}

type SignInNode = Extract<ComponentOf<'native'>, { island: 'sign_in' }>;

/** `signInUrl` with `return_to` appended. */
export function signInHref(signInUrl: string, returnTo: string): string {
  const sep = signInUrl.includes('?') ? '&' : '?';
  return `${signInUrl}${sep}return_to=${encodeURIComponent(returnTo)}`;
}

export class BaldosaSignIn extends LitElement {
  static override properties = {
    node: { attribute: false },
    services: { attribute: false },
    leaving: { state: true },
  };

  declare node: SignInNode;
  declare services: SignInServices;
  declare leaving: boolean;

  constructor() {
    super();
    this.leaving = false;
  }

  /** Light DOM, styled by the enclosing `<bui-screen>`. */
  protected override createRenderRoot(): HTMLElement {
    return this;
  }

  private get href(): string {
    return signInHref(this.services.signInUrl, this.services.returnTo());
  }

  private readonly onClick = (e: MouseEvent): void => {
    e.preventDefault();
    if (this.leaving) return;
    this.leaving = true;
    const go =
      this.services.navigate ??
      ((url: string) => {
        window.location.assign(url);
      });
    go(this.href);
  };

  override render() {
    return html`<div class="sign-in stack v gap-m">
      <p class="text tone-secondary">
        One ehsandar.dev account signs you in to Baldosa and our other apps.
      </p>
      <a
        class=${buttonVariants()}
        href=${this.href}
        style="text-decoration: none"
        @click=${this.onClick}
        aria-busy=${this.leaving ? 'true' : 'false'}
      >
        <span class="btn-label">Sign in</span>
      </a>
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
