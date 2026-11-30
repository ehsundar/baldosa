/**
 * Native shell overlays: toasts (a polite live region) and the confirmation dialog used by
 * `confirm` props and untrusted `open_url` (docs/12-server-driven-ui.md §4.2, §4.3).
 */
import { LitElement, css, html, nothing } from 'lit';
import { repeat } from 'lit/directives/repeat.js';
import { buiTokens } from '../bui/styles';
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
    buiTokens,
    css`
      :host {
        position: absolute;
        left: 50%;
        bottom: 1.5rem;
        transform: translateX(-50%);
        z-index: 4;
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: 0.5rem;
        pointer-events: none;
        width: min(30rem, calc(100% - 2rem));
      }
      .toast {
        pointer-events: auto;
        padding: 0.625rem 1rem;
        border-radius: var(--bui-r);
        background: #23262d;
        color: #f3f4f6;
        box-shadow: 0 4px 16px rgb(0 0 0 / 30%);
        border-inline-start: 4px solid transparent;
        overflow-wrap: anywhere;
      }
      .tone-info {
        border-color: var(--bui-info);
      }
      .tone-positive {
        border-color: var(--bui-positive);
      }
      .tone-warning {
        border-color: var(--bui-warning);
      }
      .tone-danger {
        border-color: var(--bui-danger);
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
    return html`<div role="status" aria-live="polite">
      ${repeat(
        this.toasts,
        (t) => t.id,
        (t) => html`<div class="toast tone-${t.tone}">${t.text}</div>`,
      )}
    </div>`;
  }
}

export class BaldosaConfirm extends LitElement {
  static override properties = { current: { state: true } };

  static override styles = [
    buiTokens,
    css`
      dialog {
        border: 0;
        border-radius: var(--bui-r);
        padding: 1.25rem;
        width: min(24rem, calc(100% - 2rem));
        background: var(--bui-bg);
        color: var(--bui-fg);
      }
      dialog::backdrop {
        background: rgb(0 0 0 / 45%);
      }
      h2 {
        margin: 0 0 0.5rem;
        font-size: 1.125rem;
      }
      p {
        margin: 0 0 1rem;
        overflow-wrap: anywhere;
        color: var(--bui-fg-2);
      }
      .buttons {
        display: flex;
        justify-content: flex-end;
        gap: 0.5rem;
        flex-wrap: wrap;
      }
      button {
        font: inherit;
        font-weight: 600;
        min-height: 2.75rem;
        padding: 0.5rem 1rem;
        border-radius: var(--bui-r);
        border: 0;
        cursor: pointer;
        background: var(--bui-surface);
        color: var(--bui-fg);
      }
      button.primary {
        background: var(--bui-tint);
        color: #fff;
      }
      button.destructive {
        background: var(--bui-danger);
        color: #fff;
      }
    `,
  ];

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
      aria-labelledby="confirm-title"
      @cancel=${(e: Event) => {
        e.preventDefault();
        this.finish(false);
      }}
    >
      <h2 id="confirm-title">${c.title}</h2>
      ${typeof c.message === 'string' ? html`<p>${c.message}</p>` : nothing}
      <div class="buttons">
        <button
          type="button"
          @click=${() => {
            this.finish(false);
          }}
        >
          ${c.cancel_label}
        </button>
        <button
          type="button"
          class=${c.destructive ? 'destructive' : 'primary'}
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
