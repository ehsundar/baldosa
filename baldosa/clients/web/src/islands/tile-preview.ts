/**
 * `tile_preview` island (docs/12-server-driven-ui.md §4.2): a tile drawn the way the wall draws it —
 * the accent colour as the base, the square picture covering it once loaded, a thin tile outline. It
 * uses DOM layers rather than a second WebGL context (one context per page stays the budget); the
 * pixels match because the wall also shows the square variant over the accent colour.
 *
 * `live`: before the form is saved, the preview follows the islands of its form (`form-link.ts`):
 * - picture: `image_upload`'s first picture (its processed variant, or the local crop while it
 *   uploads); no pictures → accent only;
 * - colour: the `colour_picker`'s value when the form has one, else the tile picture's accent
 *   (docs/08 §4: the renter's override, else the accent of picture 0), else the prop;
 * - title: a `title` text input of the form, shown under the tile and used as its label.
 * A plain `accent_color` text field (the colour picker's fallback) is followed too.
 */
import { LitElement, html, nothing } from 'lit';
import { EMPTY_TILE_COLOUR } from '../grid/renderer';
import { styleMap } from 'lit/directives/style-map.js';
import type { IslandRenderer } from '../bui/host';
import { safeColour } from '../bui/format';
import type { ComponentOf } from '../bui/types';
import { safeMediaUrl } from '../bui/values';
import { currentIslandFields, linkScope, onIslandField, type IslandField } from './form-link';

type PreviewNode = Extract<ComponentOf<'native'>, { island: 'tile_preview' }>;

/** The form field a live preview follows for its colour when there is no colour picker island. */
export const LIVE_COLOUR_FIELD = 'accent_color';
/** The form field a live preview follows for its title. */
export const LIVE_TITLE_FIELD = 'title';

/** Empty-tile colour: the wall's, so the preview matches what the wall draws. */
const EMPTY_TILE = EMPTY_TILE_COLOUR;

export interface LiveState {
  /** `undefined` = no `image_upload` seen: keep the prop. */
  readonly image?: string | null;
  readonly imageAccent?: string | null;
  /** `undefined` = no colour picker seen. */
  readonly pickerColour?: string | null;
  readonly typedColour?: string | null;
  readonly title?: string | null;
}

/** What a live preview draws, from its props and what it has seen in the form. */
export function resolvePreview(
  props: { accent_color: string; image_url?: string | null; alt: string },
  live: LiveState,
): { accent: string; image: string | null; label: string } {
  const accent =
    (live.pickerColour !== undefined ? live.pickerColour : null) ??
    live.typedColour ??
    (live.image !== undefined ? live.imageAccent : null) ??
    safeColour(props.accent_color) ??
    EMPTY_TILE;
  const image = live.image !== undefined ? live.image : safeMediaUrl(props.image_url);
  const title = live.title?.trim() ?? '';
  return { accent, image, label: title === '' ? props.alt : title };
}

export class BaldosaTilePreview extends LitElement {
  static override properties = {
    node: { attribute: false },
    live: { state: true },
    loaded: { state: true },
  };

  declare node: PreviewNode;
  declare live: LiveState;
  declare loaded: boolean;
  private scope: (EventTarget & ParentNode) | null = null;
  private unlink: (() => void) | null = null;
  private shownImage: string | null = null;

  constructor() {
    super();
    this.live = {};
    this.loaded = false;
  }

  protected override createRenderRoot(): HTMLElement {
    return this;
  }

  protected override firstUpdated(): void {
    if (this.node.props.live !== true) return;
    const scope = linkScope(this);
    this.scope = scope;
    for (const f of currentIslandFields(scope)) this.follow(f);
    const title = scope.querySelector<HTMLInputElement>(`input[name="${LIVE_TITLE_FIELD}"]`);
    if (title) this.live = { ...this.live, title: title.value };
    this.unlink = onIslandField(scope, (f) => {
      this.follow(f);
    });
    scope.addEventListener('input', this.onInput);
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.unlink?.();
    this.unlink = null;
    this.scope?.removeEventListener('input', this.onInput);
    this.scope = null;
  }

  private follow(f: IslandField): void {
    if (f.kind === 'image_upload') {
      this.live = {
        ...this.live,
        image: safeMediaUrl(f.tile?.url) ?? (f.tile?.url?.startsWith('blob:') ? f.tile.url : null),
        imageAccent: f.tile?.accent ?? null,
      };
    } else {
      this.live = { ...this.live, pickerColour: f.colour };
    }
  }

  private readonly onInput = (e: Event): void => {
    const t = e.target as HTMLInputElement | null;
    if (t?.name === LIVE_COLOUR_FIELD) {
      const c = safeColour(t.value);
      if (c) this.live = { ...this.live, typedColour: c };
    } else if (t?.name === LIVE_TITLE_FIELD) {
      this.live = { ...this.live, title: t.value };
    }
  };

  protected override willUpdate(): void {
    const { image } = resolvePreview(this.node.props, this.live);
    if (image !== this.shownImage) {
      this.shownImage = image;
      this.loaded = false;
    }
  }

  override render() {
    const p = this.node.props;
    const { accent, image, label } = resolvePreview(p, this.live);
    const showTitle = p.live === true && this.live.title !== undefined && label !== '';
    return html`<figure class="tile-preview-figure">
      <div
        class="tile-preview"
        role="img"
        aria-label=${label}
        style=${styleMap({ backgroundColor: accent })}
      >
        ${
          image
            ? html`<img
                src=${image}
                alt=""
                decoding="async"
                style=${styleMap({ opacity: this.loaded ? '1' : '0' })}
                @load=${() => {
                  this.loaded = true;
                }}
              />`
            : nothing
        }
      </div>
      ${showTitle ? html`<figcaption class="tile-preview-title">${label}</figcaption>` : nothing}
    </figure>`;
  }
}

if (!customElements.get('baldosa-tile-preview')) {
  customElements.define('baldosa-tile-preview', BaldosaTilePreview);
}

export const tilePreviewIsland: IslandRenderer = (node) =>
  node.island === 'tile_preview'
    ? html`<baldosa-tile-preview .node=${node}></baldosa-tile-preview>`
    : null;
