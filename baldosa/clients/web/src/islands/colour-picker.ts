/**
 * `colour_picker` island (docs/12-server-driven-ui.md §4.2): writes `#RRGGBB` (upper case) into the
 * enclosing form under `name`.
 *
 * - A hex field (lenient: `#abc`, `aabbcc` are accepted and normalised on blur).
 * - Suggested swatches: the accents of the form's pictures (tile first; from `image_upload`, see
 *   `form-link.ts`) and the value the screen arrived with.
 * - A saturation/value area (a focusable 2-D slider: arrow keys, Shift for bigger steps, pointer
 *   drag) and a native hue slider, inside a disclosure so the common case stays compact.
 */
import { html, nothing, type PropertyValues } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import { live } from 'lit/directives/live.js';
import type { IslandRenderer } from '../bui/host';
import { InputElement } from '../bui/elements/inputs';
import type { ComponentOf, FormValue } from '../bui/types';
import { hexToHsv, hsvToHex, hueColour, normaliseHex, type Hsv } from './colour';
import {
  currentIslandFields,
  emitIslandField,
  linkScope,
  onIslandField,
  type IslandField,
  type IslandFieldSource,
} from './form-link';

type PickerNode = Extract<ComponentOf<'native'>, { island: 'colour_picker' }>;
export type ColourPickerProps = PickerNode['props'];

/** Arrow-key steps of the saturation/value area (share of the range); Shift: the larger one. */
const AREA_STEP = 0.01;
const AREA_STEP_FAST = 0.1;

export const COLOUR_REQUIRED = 'Choose a colour.';
export const COLOUR_INVALID = 'Use a colour like #1A2B3C.';

export class BaldosaColourPicker
  extends InputElement<ColourPickerProps>
  implements IslandFieldSource
{
  static override properties = {
    ...InputElement.properties,
    hsv: { state: true },
    text: { state: true },
    suggestions: { state: true },
  };

  /** The colour being edited (HSV keeps the hue when the colour is grey). */
  declare hsv: Hsv | null;
  /** The hex field's text (may be mid-edit and invalid). */
  declare text: string;
  declare suggestions: readonly string[];
  private unlink: (() => void) | null = null;
  private initial: string | null = null;
  private dragging = false;
  private readonly areaId = `${this.controlId}-area`;
  private readonly hueId = `${this.controlId}-hue`;

  constructor() {
    super();
    this.hsv = null;
    this.text = '';
    this.suggestions = [];
  }

  override connectedCallback(): void {
    super.connectedCallback();
    this.setAttribute('data-island-field', '');
  }

  protected override firstUpdated(): void {
    const scope = linkScope(this);
    for (const f of currentIslandFields(scope)) this.follow(f);
    this.unlink = onIslandField(scope, (f) => {
      this.follow(f);
    });
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.unlink?.();
    this.unlink = null;
  }

  protected resetValue(): void {
    const v = typeof this.node.value === 'string' ? normaliseHex(this.node.value) : null;
    this.initial = v;
    this.hsv = v ? hexToHsv(v) : null;
    this.text = v ?? '';
  }

  protected override updated(changed: PropertyValues): void {
    super.updated(changed);
    if (changed.has('hsv')) emitIslandField(this, this.islandField());
  }

  /** The current colour, `#RRGGBB` upper case, or `null`. */
  get colour(): string | null {
    return this.hsv ? hsvToHex(this.hsv) : null;
  }

  formValue(): FormValue | undefined {
    // Mid-edit invalid text is submitted as typed so the server reports it like the fallback would.
    const typed = this.text.trim();
    if (typed !== '' && normaliseHex(typed) === null) return typed;
    return this.colour ?? undefined;
  }

  check(): string | null {
    const typed = this.text.trim();
    if (typed !== '' && normaliseHex(typed) === null) return COLOUR_INVALID;
    if (this.node.required === true && this.colour === null) return COLOUR_REQUIRED;
    return null;
  }

  islandField(): IslandField {
    return { kind: 'colour_picker', name: this.node.name, colour: this.colour };
  }

  private follow(f: IslandField): void {
    if (f.kind !== 'image_upload') return;
    const list = [...f.accents];
    if (this.initial && !list.includes(this.initial)) list.push(this.initial);
    this.suggestions = list;
  }

  private setHsv(hsv: Hsv): void {
    this.hsv = hsv;
    this.text = hsvToHex(hsv);
    if (this.error) this.error = null;
  }

  private setHex(hex: string): void {
    const hsv = hexToHsv(hex, this.hsv?.h ?? 0);
    if (hsv) this.setHsv(hsv);
  }

  private readonly onText = (e: Event): void => {
    this.text = (e.target as HTMLInputElement).value;
    const hex = normaliseHex(this.text);
    if (hex) {
      this.hsv = hexToHsv(hex, this.hsv?.h ?? 0);
      if (this.error) this.error = null;
    } else if (this.text.trim() === '') {
      this.hsv = null;
    }
  };

  private readonly onTextBlur = (): void => {
    const hex = normaliseHex(this.text);
    if (hex) this.text = hex;
  };

  private areaFromPointer(e: PointerEvent): void {
    const el = e.currentTarget as HTMLElement;
    const r = el.getBoundingClientRect();
    if (!(r.width > 0 && r.height > 0)) return;
    const s = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    const v = Math.min(1, Math.max(0, 1 - (e.clientY - r.top) / r.height));
    this.setHsv({ h: this.hsv?.h ?? 0, s, v });
  }

  private readonly onAreaDown = (e: PointerEvent): void => {
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    (e.currentTarget as HTMLElement).focus();
    this.dragging = true;
    this.areaFromPointer(e);
  };

  private readonly onAreaMove = (e: PointerEvent): void => {
    if (this.dragging) this.areaFromPointer(e);
  };

  private readonly onAreaUp = (): void => {
    this.dragging = false;
  };

  private readonly onAreaKey = (e: KeyboardEvent): void => {
    const cur = this.hsv ?? { h: 0, s: 0, v: 0 };
    const step = e.shiftKey ? AREA_STEP_FAST : AREA_STEP;
    const clamp = (x: number): number => Math.min(1, Math.max(0, x));
    const next: Record<string, Hsv> = {
      ArrowRight: { ...cur, s: clamp(cur.s + step) },
      ArrowLeft: { ...cur, s: clamp(cur.s - step) },
      ArrowUp: { ...cur, v: clamp(cur.v + step) },
      ArrowDown: { ...cur, v: clamp(cur.v - step) },
      Home: { ...cur, s: 0 },
      End: { ...cur, s: 1 },
      PageUp: { ...cur, v: 1 },
      PageDown: { ...cur, v: 0 },
    };
    const hsv = next[e.key];
    if (!hsv) return;
    e.preventDefault();
    this.setHsv(hsv);
  };

  override render() {
    const n = this.node;
    const colour = this.colour;
    const hsv = this.hsv ?? { h: 0, s: 0, v: 0 };
    const pct = (x: number): string => `${Math.round(x * 100)}%`;
    return html`<div class="field colour-picker">
      <label class="label" for=${this.controlId}
        >${n.label}${
          n.required ? html`<span class="required" aria-hidden="true"> *</span>` : nothing
        }</label
      >
      <div class="cp-row">
        <span
          class="cp-current ${colour ? '' : 'empty'}"
          aria-hidden="true"
          style=${styleMap({ backgroundColor: colour ?? 'transparent' })}
        ></span>
        <input
          id=${this.controlId}
          type="text"
          class="input cp-hex"
          inputmode="text"
          autocapitalize="characters"
          autocomplete="off"
          spellcheck="false"
          maxlength="7"
          placeholder="#RRGGBB"
          .value=${live(this.text)}
          aria-required=${n.required ? 'true' : nothing}
          aria-invalid=${this.error ? 'true' : nothing}
          aria-describedby=${this.describedBy(null)}
          @input=${this.onText}
          @blur=${this.onTextBlur}
        />
      </div>
      ${
        this.suggestions.length > 0
          ? html`<div class="cp-swatches" role="group" aria-label="Suggested colours">
              ${this.suggestions.map(
                (s, i) =>
                  html`<button
                    type="button"
                    class="cp-swatch"
                    style=${styleMap({ backgroundColor: s })}
                    aria-label=${`${i === 0 && s !== this.initial ? 'From the tile picture' : 'Suggested'} ${s}`}
                    aria-pressed=${s === colour ? 'true' : 'false'}
                    title=${s}
                    @click=${() => {
                      this.setHex(s);
                    }}
                  ></button>`,
              )}
            </div>`
          : nothing
      }
      <details class="cp-more">
        <summary>More colours</summary>
        <div
          id=${this.areaId}
          class="cp-area"
          tabindex="0"
          role="slider"
          aria-label="Saturation and brightness"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow=${Math.round(hsv.s * 100)}
          aria-valuetext=${`Saturation ${pct(hsv.s)}, brightness ${pct(hsv.v)}`}
          style=${styleMap({ backgroundColor: hueColour(hsv.h) })}
          @pointerdown=${this.onAreaDown}
          @pointermove=${this.onAreaMove}
          @pointerup=${this.onAreaUp}
          @pointercancel=${this.onAreaUp}
          @keydown=${this.onAreaKey}
        >
          <span
            class="cp-thumb"
            aria-hidden="true"
            style=${styleMap({
              left: pct(hsv.s),
              top: pct(1 - hsv.v),
              backgroundColor: colour ?? 'transparent',
            })}
          ></span>
        </div>
        <label class="label cp-hue-label" for=${this.hueId}>Hue</label>
        <input
          id=${this.hueId}
          class="cp-hue"
          type="range"
          min="0"
          max="359"
          step="1"
          .value=${live(String(Math.round(hsv.h)))}
          aria-valuetext=${`${Math.round(hsv.h)} degrees`}
          @input=${(e: Event) => {
            const h = Number((e.target as HTMLInputElement).value);
            if (Number.isFinite(h)) this.setHsv({ ...hsv, h, ...(this.hsv ? {} : { s: 1, v: 1 }) });
          }}
        />
      </details>
      ${this.messages(null)}
    </div>`;
  }
}

if (!customElements.get('baldosa-colour-picker')) {
  customElements.define('baldosa-colour-picker', BaldosaColourPicker);
}

declare global {
  interface HTMLElementTagNameMap {
    'baldosa-colour-picker': BaldosaColourPicker;
  }
}

export const colourPickerIsland: IslandRenderer = (node, ctx) =>
  node.island === 'colour_picker'
    ? html`<baldosa-colour-picker .node=${node.props} .ctx=${ctx}></baldosa-colour-picker>`
    : null;
