/**
 * `<baldosa-panel>`: presents the navigator's stack over the wall (docs/12-server-driven-ui.md §4.1,
 * §13): a side panel at ≥ 900 px, a bottom sheet with `medium` / `large` detents below, and a
 * full-viewport layer for `full_screen` and `root` screens. Screens under the top one stay mounted
 * (hidden) so their form state and scroll position survive a push and Back.
 *
 * Focus: a newly shown screen focuses its title; closing the panel returns focus to where it was.
 */
import { LitElement, css, html, nothing, type PropertyValues } from 'lit';
import { repeat } from 'lit/directives/repeat.js';
import type { RenderContext } from '../bui/host';
import type { BuiScreen } from '../bui/screen';
import { buttonVariants, ui } from '../ui';
import type { Detent } from '../gen/bui';
import type { Entry } from './navigator';

/** Width from which screens open in a side panel instead of a bottom sheet (docs/12 §4.1). */
export const SIDE_PANEL_MIN_WIDTH_PX = 900;

/** How far (dp) the content of a half-open sheet must be swiped up before the sheet opens fully. */
const SCROLL_EXPAND_DP = 8;

export class BaldosaPanel extends LitElement {
  static override properties = {
    entries: { attribute: false },
    ctx: { attribute: false },
    wide: { type: Boolean },
    busy: { type: Boolean },
    detent: { state: true },
  };

  static override styles = [
    ...ui,
    css`
      :host {
        position: absolute;
        inset: 0;
        pointer-events: none;
        z-index: 2;
      }
      .layer {
        position: absolute;
        pointer-events: auto;
        overflow: hidden;
      }
      .layer.side {
        top: 0;
        right: 0;
        bottom: 0;
        width: min(var(--panel-width), 100%);
      }
      .layer.bottom {
        left: 0;
        right: 0;
        bottom: 0;
        padding-bottom: env(safe-area-inset-bottom);
        transition: height var(--duration-slow) var(--ease-out);
      }
      .layer.bottom.medium {
        height: 50%;
      }
      .layer.bottom.large {
        height: calc(100% - calc(var(--spacing) * 14) - env(safe-area-inset-top));
      }
      .layer.full {
        inset: 0;
      }
      .screens {
        position: relative;
        flex: 1 1 auto;
        min-height: 0;
      }
      bui-screen {
        position: absolute;
        inset: 0;
      }
      bui-screen[hidden] {
        display: none;
      }
      .state {
        display: grid;
        place-items: center;
        height: 100%;
        padding: calc(var(--spacing) * 6);
        text-align: center;
        font-size: var(--text-sm);
        color: var(--muted-foreground);
      }
      .state-body {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: calc(var(--spacing) * 4);
      }
      .state-body p {
        margin: 0;
      }
      .state-body p:focus {
        outline: none;
      }
      .state-actions {
        display: flex;
        gap: calc(var(--spacing) * 2);
      }
      .progress-bar {
        position: absolute;
        top: 0;
        left: 0;
        right: 0;
        pointer-events: none;
      }
    `,
  ];

  declare entries: readonly Entry[];
  declare ctx: RenderContext;
  declare wide: boolean;
  declare busy: boolean;
  declare detent: Detent;
  private shownKey: number | null = null;
  private returnFocus: HTMLElement | null = null;
  private dragStartY: number | null = null;

  constructor() {
    super();
    this.entries = [];
    this.wide = true;
    this.busy = false;
    this.detent = 'medium';
  }

  private get top(): Entry | null {
    return this.entries.at(-1) ?? null;
  }

  private detents(): Detent[] {
    // Unknown detents (a newer server) are ignored (§9).
    const known: readonly string[] = ['medium', 'large'];
    const d = (this.top?.screen?.detents ?? []).filter((x: string) => known.includes(x));
    return d.length > 0 ? d : ['medium', 'large'];
  }

  protected override willUpdate(changed: PropertyValues): void {
    if (changed.has('entries')) {
      const allowed = this.detents();
      if (!allowed.includes(this.detent)) this.detent = allowed[0] ?? 'medium';
    }
  }

  protected override updated(): void {
    const top = this.top;
    const key = top?.key ?? null;
    if (key === this.shownKey) return;
    const wasOpen = this.shownKey !== null;
    this.shownKey = key;
    if (!top) {
      // Closed: give focus back (usually the wall).
      const back = this.returnFocus;
      this.returnFocus = null;
      if (back?.isConnected) back.focus();
      return;
    }
    if (!wasOpen) this.returnFocus = deepActiveElement();
    const screen = this.renderRoot.querySelector<BuiScreen>(`bui-screen[data-key="${key}"]`);
    if (screen)
      void screen.updateComplete.then(() => {
        screen.focusTitle();
      });
    else this.renderRoot.querySelector<HTMLElement>('.state [tabindex]')?.focus();
  }

  private setDetent(d: Detent): void {
    if (this.detents().includes(d)) this.detent = d;
  }

  /** A half-open bottom sheet (scrolling its content expands it first). */
  private get halfOpenSheet(): boolean {
    const top = this.top;
    if (!top || this.wide || this.detent !== 'medium') return false;
    return top.presentation !== 'full_screen' && top.presentation !== 'root';
  }

  private touchStartY: number | null = null;

  /** Scrolling down in a half-open sheet opens it fully instead of scrolling it. */
  private readonly onSheetWheel = (e: WheelEvent): void => {
    if (!this.halfOpenSheet || e.deltaY <= 0 || !this.detents().includes('large')) return;
    e.preventDefault();
    this.setDetent('large');
  };

  private readonly onSheetTouchStart = (e: TouchEvent): void => {
    this.touchStartY = e.touches.length === 1 ? (e.touches[0]?.clientY ?? null) : null;
  };

  /** Swiping the content up in a half-open sheet opens it fully (the handle has its own drag). */
  private readonly onSheetTouchMove = (e: TouchEvent): void => {
    const start = this.touchStartY;
    const y = e.touches[0]?.clientY;
    if (start === null || y === undefined || !this.halfOpenSheet) return;
    if (start - y < SCROLL_EXPAND_DP || !this.detents().includes('large')) return;
    this.touchStartY = null;
    if (e.cancelable) e.preventDefault();
    this.setDetent('large');
  };

  private readonly onHandleKey = (e: KeyboardEvent): void => {
    if (e.key === 'ArrowUp') this.setDetent('large');
    else if (e.key === 'ArrowDown') this.setDetent('medium');
    else return;
    e.preventDefault();
  };

  private readonly onPointerDown = (e: PointerEvent): void => {
    this.dragStartY = e.clientY;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
  };

  private readonly onPointerUp = (e: PointerEvent): void => {
    const start = this.dragStartY;
    this.dragStartY = null;
    if (start === null) return;
    const dy = e.clientY - start;
    if (Math.abs(dy) < 8) {
      this.setDetent(this.detent === 'medium' ? 'large' : 'medium');
    } else if (dy < 0) {
      this.setDetent('large');
    } else if (this.detent === 'large') {
      this.setDetent('medium');
    } else {
      this.dispatchEvent(new CustomEvent('bui-close', { bubbles: true, composed: true }));
    }
  };

  private renderEntry(entry: Entry, index: number) {
    const top = index === this.entries.length - 1;
    if (entry.screen) {
      return html`<bui-screen
        data-key=${entry.key}
        ?hidden=${!top}
        aria-hidden=${top ? nothing : 'true'}
        .screen=${entry.screen}
        .ctx=${this.ctx}
        .chrome=${{
          back: index > 0 && entry.presentation !== 'root',
          close: entry.presentation !== 'root',
        }}
      ></bui-screen>`;
    }
    if (!top) return nothing;
    return html`<div class="state" role="status">
      ${
        entry.status === 'error'
          ? html`<div class="state-body">
              <p tabindex="-1">${entry.error}</p>
              <div class="state-actions">
                <button
                  type="button"
                  class=${buttonVariants({ variant: 'outline' })}
                  @click=${() => {
                    this.dispatchEvent(
                      new CustomEvent('bui-close', { bubbles: true, composed: true }),
                    );
                  }}
                >
                  Close
                </button>
                <button
                  type="button"
                  class=${buttonVariants()}
                  @click=${() => {
                    this.dispatchEvent(new CustomEvent('panel-retry', { detail: entry }));
                  }}
                >
                  Try again
                </button>
              </div>
            </div>`
          : html`<div class="state-body">
              <span class="spinner" aria-hidden="true"></span>
              <p tabindex="-1">Loading…</p>
            </div>`
      }
    </div>`;
  }

  override render() {
    const top = this.top;
    if (!top)
      return this.busy
        ? html`<div class="progress-bar" role="progressbar" aria-label="Loading"></div>`
        : nothing;
    const full = top.presentation === 'full_screen' || top.presentation === 'root';
    const mode = full
      ? 'full sheet-full'
      : this.wide
        ? 'side sheet-right'
        : `bottom sheet-bottom ${this.detent}`;
    const title = top.screen?.title ?? '';
    return html`<div
      class="layer sheet ${mode}"
      role="dialog"
      aria-modal=${full ? 'true' : 'false'}
      aria-label=${title || 'Details'}
      @wheel=${this.onSheetWheel}
      @touchstart=${this.onSheetTouchStart}
      @touchmove=${this.onSheetTouchMove}
    >
      ${
        !full && !this.wide
          ? html`<button
              class="sheet-handle"
              type="button"
              aria-label=${this.detent === 'medium' ? 'Expand' : 'Collapse'}
              @keydown=${this.onHandleKey}
              @pointerdown=${this.onPointerDown}
              @pointerup=${this.onPointerUp}
            ></button>`
          : nothing
      }
      <div class="screens">
        ${repeat(
          this.entries,
          (e) => e.key,
          (e, i) => this.renderEntry(e, i),
        )}
        ${this.busy ? html`<div class="progress-bar" role="progressbar" aria-label="Loading"></div>` : nothing}
      </div>
    </div>`;
  }
}

/** The focused element, looking through shadow roots. */
function deepActiveElement(): HTMLElement | null {
  let el: Element | null = document.activeElement;
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
  return el instanceof HTMLElement ? el : null;
}

if (!customElements.get('baldosa-panel')) customElements.define('baldosa-panel', BaldosaPanel);

declare global {
  interface HTMLElementEventMap {
    'panel-retry': CustomEvent<Entry>;
  }
}
