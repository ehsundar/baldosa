/**
 * Native shell overlays: toasts (a polite live region) and the confirmation dialog used by
 * `confirm` props and untrusted `open_url` (docs/12-server-driven-ui.md §4.2, §4.3).
 */
import { LitElement, css, html, nothing } from 'lit';
import { repeat } from 'lit/directives/repeat.js';
import { TONE_ICON, buttonVariants, cn, toneClass, ui } from '../ui';
import { iconSvg } from '../bui/icons';
import { TONES, enumOr, str, type Confirm, type Toast } from '../bui/types';

/** How long a toast stays on screen. */
export const TOAST_MS = 4000;
/** Toasts shown at once; older ones are dropped. */
export const MAX_TOASTS = 3;

interface ShownToast {
  readonly id: number;
  readonly text: string;
  readonly tone: (typeof TONES)[number];
}

export class BaldosaToasts extends LitElement {
  static override properties = { toasts: { state: true } };

  static override styles = [
    ...ui,
    css`
      :host {
        position: absolute;
        left: 50%;
        bottom: calc(
          var(--tab-bar-clearance) + calc(var(--spacing) * 2) + env(safe-area-inset-bottom)
        );
        transform: translateX(-50%);
        z-index: 4;
        pointer-events: none;
        width: min(22rem, calc(100% - calc(var(--spacing) * 8)));
      }
      .stack {
        display: flex;
        flex-direction: column;
        gap: calc(var(--spacing) * 2);
      }
      .toast {
        pointer-events: auto;
      }
    `,
  ];

  declare toasts: ShownToast[];
  private nextId = 1;

  constructor() {
    super();
    this.toasts = [];
  }

  show(toast: Toast): void {
    const shown: ShownToast = {
      id: this.nextId++,
      text: str(toast.text),
      tone: enumOr(toast.tone, TONES, 'neutral'),
    };
    this.toasts = [...this.toasts, shown].slice(-MAX_TOASTS);
    setTimeout(() => {
      this.toasts = this.toasts.filter((t) => t !== shown);
    }, TOAST_MS);
  }

  override render() {
    return html`<div class="stack" role="status" aria-live="polite">
      ${repeat(
        this.toasts,
        (t) => t.id,
        (t) =>
          html`<div class=${cn('toast', toneClass('toast', t.tone), `tone-${t.tone}`)}>
            ${iconSvg(TONE_ICON[t.tone])}<span>${t.text}</span>
          </div>`,
      )}
    </div>`;
  }
}

export class BaldosaConfirm extends LitElement {
  static override properties = { current: { state: true } };

  static override styles = [...ui];

  declare current: { confirm: Confirm; resolve: (ok: boolean) => void } | null;

  constructor() {
    super();
    this.current = null;
  }

  /** Shows the dialog; resolves `true` when confirmed. A second request cancels the first. */
  ask(confirm: Confirm): Promise<boolean> {
    this.current?.resolve(false);
    return new Promise<boolean>((resolve) => {
      this.current = { confirm, resolve };
      void this.updateComplete.then(() => {
        const dialog = this.renderRoot.querySelector('dialog');
        if (dialog && !dialog.open) {
          if (typeof dialog.showModal === 'function') dialog.showModal();
          else dialog.setAttribute('open', '');
        }
      });
    });
  }

  get open(): boolean {
    return this.current !== null;
  }

  private finish(ok: boolean): void {
    const cur = this.current;
    this.current = null;
    const dialog = this.renderRoot.querySelector('dialog');
    if (dialog?.open) dialog.close();
    cur?.resolve(ok);
  }

  override render() {
    const c = this.current?.confirm;
    if (!c) return nothing;
    return html`<dialog
      class="dialog"
      aria-labelledby="confirm-title"
      @cancel=${(e: Event) => {
        e.preventDefault();
        this.finish(false);
      }}
    >
      <div class="dialog-header">
        <h2 id="confirm-title" class="dialog-title">${c.title}</h2>
        ${typeof c.message === 'string' ? html`<p class="dialog-description">${c.message}</p>` : nothing}
      </div>
      <div class="dialog-footer">
        <button
          type="button"
          class=${buttonVariants({ variant: 'outline' })}
          @click=${() => {
            this.finish(false);
          }}
        >
          ${c.cancel_label}
        </button>
        <button
          type="button"
          class=${buttonVariants({ variant: c.destructive ? 'destructive' : 'default' })}
          autofocus
          @click=${() => {
            this.finish(true);
          }}
        >
          ${c.confirm_label}
        </button>
      </div>
    </dialog>`;
  }
}

if (!customElements.get('baldosa-toasts')) customElements.define('baldosa-toasts', BaldosaToasts);
if (!customElements.get('baldosa-confirm'))
  customElements.define('baldosa-confirm', BaldosaConfirm);
