/**
 * `tile_preview` island (docs/12-server-driven-ui.md §4.2): a tile drawn the way the wall draws it —
 * the accent colour as the base, the square picture covering it once loaded, a thin tile outline. It
 * uses DOM layers rather than a second WebGL context (one context per page stays the budget); the
 * pixels match because the wall also shows the square variant over the accent colour.
 *
 * `live` (follow the form's `image_upload` / `colour_picker` before saving) arrives with those
 * islands in M4; until then the preview follows a form input named like the colour picker would
 * write (`accent_color`) when it is a valid `#RRGGBB` value.
 */
import { LitElement, html, nothing } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import type { IslandRenderer } from '../bui/host';
import { safeColour } from '../bui/format';
import type { ComponentOf } from '../bui/types';
import { safeMediaUrl } from '../bui/values';

type PreviewNode = Extract<ComponentOf<'native'>, { island: 'tile_preview' }>;

/** The form field a live preview follows for its colour. */
export const LIVE_COLOUR_FIELD = 'accent_color';

export class BaldosaTilePreview extends LitElement {
  static override properties = {
    node: { attribute: false },
    liveColour: { state: true },
    loaded: { state: true },
  };

  declare node: PreviewNode;
  declare liveColour: string | null;
  declare loaded: boolean;
  private form: HTMLFormElement | null = null;

  constructor() {
    super();
    this.liveColour = null;
    this.loaded = false;
  }

  protected override createRenderRoot(): HTMLElement {
    return this;
  }

  protected override firstUpdated(): void {
    if (this.node.props.live !== true) return;
    this.form = this.closest('form');
    this.form?.addEventListener('input', this.onInput);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.form?.removeEventListener('input', this.onInput);
    this.form = null;
  }

  private readonly onInput = (e: Event): void => {
    const t = e.target as HTMLInputElement | null;
    if (t?.name !== LIVE_COLOUR_FIELD) return;
    const c = safeColour(t.value);
    if (c) this.liveColour = c;
  };

  override render() {
    const p = this.node.props;
    const accent = this.liveColour ?? safeColour(p.accent_color) ?? '#12151C';
    const src = safeMediaUrl(p.image_url);
    return html`<div
      class="tile-preview"
      role="img"
      aria-label=${p.alt}
      style=${styleMap({ backgroundColor: accent })}
    >
      ${
        src
          ? html`<img
              src=${src}
              alt=""
              decoding="async"
              style=${styleMap({ opacity: this.loaded ? '1' : '0' })}
              @load=${() => {
                this.loaded = true;
              }}
            />`
          : nothing
      }
    </div>`;
  }
}

if (!customElements.get('baldosa-tile-preview')) {
  customElements.define('baldosa-tile-preview', BaldosaTilePreview);
}

export const tilePreviewIsland: IslandRenderer = (node) =>
  node.island === 'tile_preview'
    ? html`<baldosa-tile-preview .node=${node}></baldosa-tile-preview>`
    : null;
