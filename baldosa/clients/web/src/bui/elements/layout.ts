/**
 * Layout components: `vstack`, `hstack`, `section`, `list` (with pagination), `row`, `spacer`,
 * `divider`, `card` (docs/12-server-driven-ui.md §4.2).
 */
import { html, nothing, type PropertyValues, type TemplateResult } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import { BuiElement, emitAction } from '../base';
import type { RenderContext } from '../host';
import { iconSvg } from '../icons';
import { renderChildren, renderComponent } from '../render';
import {
  ALIGNS,
  SPACINGS,
  TEXT_TONES,
  TONES,
  enumOr,
  isObject,
  str,
  type ComponentOf,
} from '../types';
import { avatar, displayValue, safeMediaUrl, swatch } from '../values';
import { safeColour } from '../format';
import { BADGE_TONE, badgeVariants, buttonVariants, type Tone } from '../../ui';

const badgeForTone = (tone: Tone): string =>
  badgeVariants({ variant: BADGE_TONE[tone], class: `tone-${tone}` });

class StackElement extends BuiElement<ComponentOf<'vstack'> | ComponentOf<'hstack'>> {
  protected axis: 'v' | 'h' = 'v';

  override render() {
    const spacing = enumOr(this.node.spacing, SPACINGS, 'm');
    const align = enumOr(this.node.align, ALIGNS, 'start');
    return html`<div class="stack ${this.axis} gap-${spacing} align-${align}">
      ${renderChildren(this.node.children, this.ctx)}
    </div>`;
  }
}

export class BuiVstack extends StackElement {}

export class BuiHstack extends StackElement {
  protected override axis: 'v' | 'h' = 'h';
}

let sectionIds = 0;

export class BuiSection extends BuiElement<ComponentOf<'section'>> {
  private readonly headingId = `bui-section-${++sectionIds}`;

  override render() {
    const { title, footer, children } = this.node;
    const kids = renderChildren(children, this.ctx);
    return html`<section
      class="section"
      aria-labelledby=${typeof title === 'string' ? this.headingId : nothing}
    >
      ${typeof title === 'string' ? html`<h2 id=${this.headingId}>${title}</h2>` : nothing}
      ${kids.length > 0 ? html`<div class="group">${kids}</div>` : nothing}
      ${typeof footer === 'string' ? html`<p class="section-footer">${footer}</p>` : nothing}
    </section>`;
  }
}

type RowData = Omit<ComponentOf<'row'>, 'type'>;

function leading(row: RowData): TemplateResult | typeof nothing {
  const l: unknown = row.leading;
  if (!isObject(l)) return nothing;
  switch (l.type) {
    case 'icon': {
      const icon = iconSvg(l.icon);
      return icon ? html`<span class="leading icon-box">${icon}</span>` : nothing;
    }
    case 'image': {
      const src = safeMediaUrl(l.url);
      return src
        ? html`<img class="leading thumb" src=${src} alt=${str(l.alt)} loading="lazy" />`
        : nothing;
    }
    case 'avatar':
      return html`<span class="leading">${avatar(str(l.name), l.url, 'small')}</span>`;
    case 'colour': {
      const c = safeColour(l.colour);
      return c ? html`<span class="leading">${swatch(c)}</span>` : nothing;
    }
    default:
      return nothing;
  }
}

function trailing(row: RowData, ctx: RenderContext): TemplateResult | typeof nothing {
  const t: unknown = row.trailing;
  if (!isObject(t)) return nothing;
  switch (t.type) {
    case 'text':
      return html`<span class="trailing tone-${enumOr(t.tone, TEXT_TONES, 'default')}"
        >${str(t.text)}</span
      >`;
    case 'value':
      return html`<span class="trailing">${displayValue(t.value, ctx.theme, true)}</span>`;
    case 'badge':
      return html`<span class="trailing"
        ><span class=${badgeForTone(enumOr(t.tone, TONES, 'neutral'))}>${str(t.text)}</span></span
      >`;
    default:
      return nothing;
  }
}

/** One row (also used for `list.rows`, which carry no `type`). */
export function renderRow(row: RowData, ctx: RenderContext, host: HTMLElement): TemplateResult {
  const action: unknown = row.action;
  const content = html`${leading(row)}
    <span class="row-text">
      <span class="row-title">${row.title}</span>
      ${typeof row.subtitle === 'string' ? html`<span class="row-subtitle">${row.subtitle}</span>` : nothing}
    </span>
    ${trailing(row, ctx)}`;
  if (!isObject(action)) {
    return typeof row.a11y_label === 'string'
      ? html`<div class="row" role="group" aria-label=${row.a11y_label}>${content}</div>`
      : html`<div class="row">${content}</div>`;
  }
  const mark =
    action.type === 'navigate'
      ? html`<span class="row-mark">${iconSvg('chevron_right')}</span>`
      : action.type === 'open_url'
        ? html`<span class="row-mark" title="Opens outside Baldosa">${iconSvg('external')}</span>`
        : nothing;
  return html`<button
    type="button"
    class="row interactive"
    aria-label=${row.a11y_label ?? nothing}
    @click=${() => void emitAction(host, action)}
  >
    ${content}${mark}
  </button>`;
}

export class BuiRow extends BuiElement<ComponentOf<'row'>> {
  override render() {
    return renderRow(this.node, this.ctx, this);
  }
}

/** Skeleton rows shown while a page loads (`placeholder_rows`). */
export const DEFAULT_PLACEHOLDER_ROWS = 3;

/** Finds the first `list` with `id` anywhere in a component tree. */
export function findList(nodes: unknown, id: string): ComponentOf<'list'> | null {
  if (!Array.isArray(nodes)) return null;
  for (const n of nodes) {
    if (!isObject(n)) continue;
    if (n.type === 'list' && n.id === id) return n as unknown as ComponentOf<'list'>;
    for (const key of ['children', 'body', 'footer']) {
      const found = findList(n[key], id);
      if (found) return found;
    }
  }
  return null;
}

export class BuiList extends BuiElement<ComponentOf<'list'>> {
  static override properties = {
    ...BuiElement.properties,
    rows: { state: true },
    next: { state: true },
    loading: { state: true },
    failed: { state: true },
  };

  declare rows: RowData[];
  declare next: string | null;
  declare loading: boolean;
  declare failed: boolean;
  private observer: IntersectionObserver | null = null;
  private observed: Element | null = null;

  protected override willUpdate(changed: PropertyValues): void {
    if (changed.has('node')) {
      this.rows = Array.isArray(this.node.rows) ? [...this.node.rows] : [];
      this.next = typeof this.node.next === 'string' ? this.node.next : null;
      this.loading = false;
      this.failed = false;
    }
  }

  override disconnectedCallback(): void {
    super.disconnectedCallback();
    this.observer?.disconnect();
    this.observer = null;
    this.observed = null;
  }

  protected override updated(): void {
    const sentinel = this.querySelector('.list-end');
    if (sentinel === this.observed) return;
    this.observer?.disconnect();
    this.observed = sentinel;
    if (!sentinel || typeof IntersectionObserver === 'undefined') return;
    this.observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void this.loadNext();
    });
    this.observer.observe(sentinel);
  }

  /** Fetches the next page and appends the rows of the same-`id` list (§4.2 Pagination). */
  async loadNext(): Promise<void> {
    const next = this.next;
    const id = this.node.id;
    if (next === null || this.loading || typeof id !== 'string') return;
    this.loading = true;
    this.failed = false;
    try {
      const screen = await this.ctx.host.fetchScreen(next);
      if (this.next !== next) return; // replaced meanwhile
      const page = findList(screen.body, id);
      this.rows = [...this.rows, ...(page?.rows ?? [])];
      this.next = typeof page?.next === 'string' ? page.next : null;
    } catch (err) {
      console.warn('baldosa: list page failed', err);
      this.failed = true;
    } finally {
      this.loading = false;
    }
  }

  override render() {
    const placeholders = this.node.placeholder_rows ?? DEFAULT_PLACEHOLDER_ROWS;
    if (this.rows.length === 0 && this.next === null) {
      return this.node.empty ? renderComponent(this.node.empty, this.ctx) : nothing;
    }
    return html`<ul class="list" aria-busy=${this.loading ? 'true' : 'false'}>
        ${this.rows.map((r) => html`<li>${renderRow(r, this.ctx, this)}</li>`)}
        ${
          this.loading
            ? Array.from(
                { length: placeholders },
                () =>
                  html`<li class="row-skeleton" aria-hidden="true">
                    <span class="skeleton"></span>
                  </li>`,
              )
            : nothing
        }
      </ul>
      ${
        this.next !== null && !this.loading
          ? this.failed
            ? html`<button
                type="button"
                class=${buttonVariants({ variant: 'ghost', class: 'list-retry' })}
                @click=${() => void this.loadNext()}
              >
                Try again
              </button>`
            : html`<div class="list-end"></div>`
          : nothing
      }`;
  }
}

export class BuiSpacer extends BuiElement<ComponentOf<'spacer'>> {
  override render() {
    return nothing;
  }
}

export class BuiDivider extends BuiElement<ComponentOf<'divider'>> {
  override render() {
    return html`<hr class="separator" />`;
  }
}

export class BuiCard extends BuiElement<ComponentOf<'card'>> {
  override render() {
    const action: unknown = this.node.action;
    const kids = renderChildren(this.node.children, this.ctx);
    if (!isObject(action)) return html`<article class="card">${kids}</article>`;
    const run = (): void => void emitAction(this, action);
    return html`<article
      class="card interactive"
      role="button"
      tabindex="0"
      @click=${run}
      @keydown=${(e: KeyboardEvent) => {
        if (e.target !== e.currentTarget) return;
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          run();
        }
      }}
    >
      ${kids}
    </article>`;
  }
}

/** Inline style helper for placeholders (kept here so layout owns aspect boxes). */
export function placeholderStyle(colour: string | null) {
  return styleMap(colour ? { backgroundColor: colour } : {});
}
