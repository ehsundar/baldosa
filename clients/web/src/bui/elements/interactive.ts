/**
 * Interactive components: `button`, `icon_button`, `link`; the `native` island wrapper; and the §9
 * placeholder for unknown components (docs/12-server-driven-ui.md §4.2, §9).
 */
import { html, nothing, type TemplateResult } from 'lit';
import { BuiElement, emitAction } from '../base';
import { iconSvg } from '../icons';
import {
  BUTTON_STYLES,
  UPDATE_TO_SEE,
  enumOr,
  isObject,
  str,
  type ComponentOf,
  type Confirm,
} from '../types';
import { actionLink } from './content';
import { buttonVariants } from '../../ui';

/** BUI button style → library button variant. */
const BUTTON_VARIANT = {
  primary: 'default',
  secondary: 'outline',
  destructive: 'destructive',
  plain: 'ghost',
} as const satisfies Record<(typeof BUTTON_STYLES)[number], string>;

function confirmOf(v: unknown): Confirm | null {
  return isObject(v) && typeof v.title === 'string' ? (v as unknown as Confirm) : null;
}

/** Shared click handling: confirm, run, and show progress until the action settles. */
abstract class ActionButton<
  T extends { action: unknown; confirm?: unknown },
> extends BuiElement<T> {
  static override properties = {
    ...BuiElement.properties,
    busy: { state: true },
  };

  declare busy: boolean;

  constructor() {
    super();
    this.busy = false;
  }

  protected async activate(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      await emitAction(this, this.node.action, confirmOf(this.node.confirm));
    } finally {
      this.busy = false;
    }
  }
}

export class BuiButton extends ActionButton<ComponentOf<'button'>> {
  override render() {
    const n = this.node;
    const style = enumOr(n.style, BUTTON_STYLES, 'secondary');
    const icon = iconSvg(n.icon);
    const busy = this.busy;
    return html`<button
      type="button"
      class=${buttonVariants({ variant: BUTTON_VARIANT[style] })}
      data-style=${style}
      ?disabled=${n.disabled === true || busy}
      aria-busy=${busy ? 'true' : nothing}
      aria-label=${n.a11y_label ?? nothing}
      @click=${() => void this.activate()}
    >
      ${busy ? html`<span class="spinner" aria-hidden="true"></span>` : icon}
      <span class="btn-label">${str(n.label)}</span>
    </button>`;
  }
}

export class BuiIconButton extends ActionButton<ComponentOf<'icon_button'>> {
  override render() {
    const n = this.node;
    const icon = iconSvg(n.icon);
    return html`<button
      type="button"
      class=${buttonVariants({ variant: 'ghost', size: icon ? 'icon' : 'sm' })}
      title=${n.label}
      aria-label=${icon ? n.label : nothing}
      ?disabled=${n.disabled === true || this.busy}
      aria-busy=${this.busy ? 'true' : nothing}
      @click=${() => void this.activate()}
    >
      ${icon ?? html`<span>${n.label}</span>`}
    </button>`;
  }
}

export class BuiLink extends BuiElement<ComponentOf<'link'>> {
  override render() {
    return actionLink(this, this.node.action, str(this.node.label), this.node.a11y_label ?? null);
  }
}

/** Hosts an implemented island's template (`render.ts` decides whether one is available). */
export class BuiNative extends BuiElement<ComponentOf<'native'>> {
  static override properties = {
    ...BuiElement.properties,
    content: { attribute: false },
  };

  declare content: TemplateResult | null;

  override render() {
    return this.content ?? nothing;
  }
}

/** "Update the app to see this." — an unknown component without a fallback (§9). */
export class BuiPlaceholder extends BuiElement<null> {
  override render() {
    return html`<p class="placeholder" role="note">${UPDATE_TO_SEE}</p>`;
  }
}
