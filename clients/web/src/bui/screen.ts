/**
 * `<bui-screen>`: renders one screen document (envelope, toolbar, body, sticky footer; docs/12 §4.1)
 * and runs the actions its components emit, scoped to this screen (forms, banners, `replace`).
 */
import { LitElement, css, html, nothing, type PropertyValues } from 'lit';
import { runAction } from './actions';
import { BUI_ACTION_EVENT, type BuiActionDetail } from './base';
import { renderBanner } from './elements/content';
import type { BuiForm } from './elements/inputs';
import type { FormScope, RenderContext, ScreenScope } from './host';
import { iconSvg } from './icons';
import { renderChildren } from './render';
import { buiStyles } from './styles';
import type { Banner, Screen } from './types';
import { buttonVariants } from '../ui';

export interface ScreenChrome {
  /** Show a back button (a pushed screen with something under it). */
  readonly back: boolean;
  /** Show a close button. */
  readonly close: boolean;
}

export class BuiScreen extends LitElement implements ScreenScope {
  static override properties = {
    screen: { attribute: false },
    ctx: { attribute: false },
    chrome: { attribute: false },
    banner: { state: true },
  };

  static override styles = [
    ...buiStyles,
    css`
      :host {
        display: flex;
        flex-direction: column;
        min-height: 0;
        height: 100%;
        background: transparent;
      }
      .bar {
        display: flex;
        align-items: center;
        gap: calc(var(--spacing) * 1);
        min-height: calc(var(--spacing) * 14);
        padding: calc(var(--spacing) * 2) calc(var(--spacing) * 3) calc(var(--spacing) * 2)
          calc(var(--spacing) * 5);
      }
      .bar h1 {
        flex: 1 1 auto;
        min-width: 0;
        margin: 0;
        font: 600 var(--text-lg) / 1.3 var(--font-sans);
        letter-spacing: -0.01em;
        overflow-wrap: anywhere;
      }
      .bar h1:focus {
        outline: none;
      }
      .bar .back {
        margin-inline-start: calc(var(--spacing) * -2);
      }
      .toolbar {
        display: flex;
        align-items: center;
        gap: calc(var(--spacing) * 1);
      }
      .body {
        flex: 1 1 auto;
        overflow-y: auto;
        overscroll-behavior: contain;
        padding: calc(var(--spacing) * 2) calc(var(--spacing) * 5) calc(var(--spacing) * 6);
        display: flex;
        flex-direction: column;
        gap: calc(var(--spacing) * 6);
      }
      .footer {
        display: flex;
        flex-direction: column;
        gap: calc(var(--spacing) * 2);
        padding: calc(var(--spacing) * 4) calc(var(--spacing) * 5);
        border-top: 1px solid var(--border);
      }
    `,
  ];

  declare screen: Screen;
  declare ctx: RenderContext;
  declare chrome: ScreenChrome;
  declare banner: Banner | null;

  constructor() {
    super();
    this.chrome = { back: false, close: false };
    this.banner = null;
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.renderRoot.addEventListener(BUI_ACTION_EVENT, this.onAction as EventListener);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.renderRoot.removeEventListener(BUI_ACTION_EVENT, this.onAction as EventListener);
  }

  protected override willUpdate(changed: PropertyValues): void {
    if (changed.has('screen')) this.banner = null;
  }

  /** Moves focus to the screen title (new screens, §11). */
  focusTitle(): void {
    this.renderRoot.querySelector<HTMLElement>('h1')?.focus();
  }

  findForm(id: string): FormScope | null {
    for (const f of this.renderRoot.querySelectorAll<BuiForm>('bui-form')) {
      if (f.formId === id) return f;
    }
    return null;
  }

  showBanner(banner: Banner | null, form: FormScope | null): void {
    if (form && 'setBanner' in form) {
      (form as BuiForm).setBanner(banner);
      return;
    }
    this.banner = banner;
    if (banner) {
      void this.updateComplete.then(() => {
        this.renderRoot.querySelector('.body')?.scrollTo({ top: 0 });
      });
    }
  }

  /** Runs an action as if a component of this screen had emitted it. */
  run(action: unknown, source: object = this): Promise<void> {
    return runAction(action, { host: this.ctx.host, scope: this, form: null, source });
  }

  private readonly onAction = (e: CustomEvent<BuiActionDetail>): void => {
    e.stopPropagation();
    const detail = e.detail;
    detail.promise = (async () => {
      if (detail.confirm && !(await this.ctx.host.confirm(detail.confirm))) return;
      const form = detail.source.closest<BuiForm>('bui-form');
      await runAction(detail.action, {
        host: this.ctx.host,
        scope: this,
        form,
        source: detail.source,
      });
    })();
  };

  override render() {
    const s = this.screen;
    const title = typeof s.title === 'string' ? s.title : '';
    const footer = renderChildren(s.footer, this.ctx);
    return html`
      <header class="bar">
        ${
          this.chrome.back
            ? html`<button
                type="button"
                class=${buttonVariants({ variant: 'ghost', size: 'icon', class: 'back' })}
                aria-label="Back"
                title="Back"
                @click=${() => {
                  this.ctx.host.dismiss();
                }}
              >
                ${iconSvg('back')}
              </button>`
            : nothing
        }
        <h1 tabindex="-1">${title}</h1>
        <div class="toolbar" role="toolbar" aria-label="Screen actions">
          ${renderChildren(s.toolbar, this.ctx)}
        </div>
        ${
          this.chrome.close
            ? html`<button
                type="button"
                class=${buttonVariants({ variant: 'ghost', size: 'icon' })}
                aria-label="Close"
                title="Close"
                @click=${() => {
                  this.dispatchEvent(
                    new CustomEvent('bui-close', { bubbles: true, composed: true }),
                  );
                }}
              >
                ${iconSvg('close')}
              </button>`
            : nothing
        }
      </header>
      <div class="body">
        ${
          this.banner
            ? renderBanner(this.banner as unknown as Record<string, unknown>, this.ctx)
            : nothing
        }
        ${renderChildren(s.body, this.ctx)}
      </div>
      ${footer.length > 0 ? html`<div class="footer">${footer}</div>` : nothing}
    `;
  }
}

declare global {
  interface HTMLElementEventMap {
    'bui-close': CustomEvent<undefined>;
  }
}
