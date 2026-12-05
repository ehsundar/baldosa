/**
 * Content components: `text`, `rich_text`, `image`, `badge`, `avatar`, `key_value`, `coin_amount`,
 * `colour_swatch`, `empty_state`, `banner` (docs/12-server-driven-ui.md §4.2). All text is rendered as
 * text; `rich_text` is built from its structured spans, never parsed (§10).
 */
import { withBase } from '../../base-path';
import { html, nothing, type TemplateResult } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import { isRoute } from '../api';
import { allowedUrl } from '../actions';
import { BuiElement, emitAction } from '../base';
import { safeColour } from '../format';
import { iconSvg } from '../icons';
import { renderComponent } from '../render';
import {
  TEXT_STYLES,
  TEXT_TONES,
  TONES,
  enumOr,
  isObject,
  num,
  str,
  type ComponentOf,
} from '../types';
import { avatar, coins, displayValue, safeMediaUrl, swatch } from '../values';
import { BADGE_TONE, TONE_ICON, badgeVariants, cn, toneClass } from '../../ui';

const HEADING_LEVEL: Partial<Record<(typeof TEXT_STYLES)[number], number>> = {
  title: 2,
  headline: 3,
};

export class BuiText extends BuiElement<ComponentOf<'text'>> {
  override render() {
    const style = enumOr(this.node.style, TEXT_STYLES, 'body');
    const tone = enumOr(this.node.tone, TEXT_TONES, 'default');
    const level = HEADING_LEVEL[style];
    return html`<p
      class="text style-${style} tone-${tone}"
      role=${level ? 'heading' : nothing}
      aria-level=${level ?? nothing}
    >
      ${str(this.node.text)}
    </p>`;
  }
}

/** An `href` for a span link (`navigate` route or allow-listed `open_url`), for semantics only. */
export function linkHref(action: Record<string, unknown>): string | null {
  if (action.type === 'navigate') return isRoute(action.route) ? withBase(action.route) : null;
  if (action.type === 'open_url') return allowedUrl(action.url)?.href ?? null;
  return null;
}

/** `<a>` that runs its action on activation; the `href` gives native link semantics. */
export function actionLink(
  host: HTMLElement,
  action: unknown,
  content: TemplateResult | string,
  a11yLabel: string | null = null,
): TemplateResult {
  const a = isObject(action) ? action : {};
  const href = linkHref(a);
  return html`<a
    class="link"
    href=${href ?? '#'}
    aria-label=${a11yLabel ?? nothing}
    rel=${a.type === 'open_url' ? 'noopener noreferrer' : nothing}
    @click=${(e: MouseEvent) => {
      e.preventDefault();
      void emitAction(host, action);
    }}
    >${content}</a
  >`;
}

export class BuiRichText extends BuiElement<ComponentOf<'rich_text'>> {
  override render() {
    const style = enumOr(this.node.style, TEXT_STYLES, 'body');
    const tone = enumOr(this.node.tone, TEXT_TONES, 'default');
    const spans = Array.isArray(this.node.spans) ? this.node.spans : [];
    return html`<p class="text style-${style} tone-${tone}">
      ${spans.map((s) => {
        let out: TemplateResult = html`${str(s.text)}`;
        if (s.italic) out = html`<em>${out}</em>`;
        if (s.bold) out = html`<strong>${out}</strong>`;
        return isObject(s.link) ? actionLink(this, s.link, out) : out;
      })}
    </p>`;
  }
}

export class BuiImage extends BuiElement<ComponentOf<'image'>> {
  override render() {
    const aspect = enumOr(this.node.aspect, ['square', 'wide', 'original'] as const, 'square');
    const src = safeMediaUrl(this.node.url);
    const placeholder = safeColour(this.node.placeholder);
    const alt = str(this.node.alt);
    return html`<div
      class="image aspect-${aspect}"
      style=${styleMap(placeholder ? { backgroundColor: placeholder } : {})}
    >
      ${
        src
          ? html`<img
              src=${src}
              alt=${alt}
              aria-hidden=${alt === '' ? 'true' : nothing}
              loading="lazy"
              decoding="async"
            />`
          : nothing
      }
    </div>`;
  }
}

export class BuiBadge extends BuiElement<ComponentOf<'badge'>> {
  override render() {
    const tone = enumOr(this.node.tone, TONES, 'neutral');
    return html`<span class=${badgeVariants({ variant: BADGE_TONE[tone], class: `tone-${tone}` })}
      >${str(this.node.text)}</span
    >`;
  }
}

export class BuiAvatar extends BuiElement<ComponentOf<'avatar'>> {
  override render() {
    const size = enumOr(this.node.size, ['small', 'medium', 'large'] as const, 'medium');
    return avatar(str(this.node.name), this.node.url, size);
  }
}

export class BuiKeyValue extends BuiElement<ComponentOf<'key_value'>> {
  override render() {
    const items = Array.isArray(this.node.items) ? this.node.items : [];
    return html`<dl class="key-value">
      ${items.map(
        (i) =>
          html`<div class="kv">
            <dt>${str(i.label)}</dt>
            <dd>${displayValue(i.value, this.ctx.theme)}</dd>
          </div>`,
      )}
    </dl>`;
  }
}

export class BuiCoinAmount extends BuiElement<ComponentOf<'coin_amount'>> {
  override render() {
    const style = enumOr(this.node.style, TEXT_STYLES, 'body');
    const tone = enumOr(this.node.tone, TEXT_TONES, 'default');
    return html`<p class="text style-${style} tone-${tone}">
      ${coins(num(this.node.amount), this.ctx.theme, this.node.signed === true)}
    </p>`;
  }
}

export class BuiColourSwatch extends BuiElement<ComponentOf<'colour_swatch'>> {
  override render() {
    const colour = safeColour(this.node.colour);
    if (!colour) return nothing;
    return html`<span class="colour-swatch">
      ${swatch(colour)}<span>${this.node.label ?? colour}</span>
    </span>`;
  }
}

export class BuiEmptyState extends BuiElement<ComponentOf<'empty_state'>> {
  override render() {
    const { icon, title, message, button } = this.node;
    const svg = iconSvg(icon);
    return html`<div class="empty-state">
      ${svg ? html`<span class="empty-icon">${svg}</span>` : nothing}
      <p class="text style-headline" role="heading" aria-level="3">${str(title)}</p>
      ${
        typeof message === 'string'
          ? html`<p class="text style-body tone-secondary">${message}</p>`
          : nothing
      }
      ${isObject(button) ? renderComponent({ ...button, type: 'button' }, this.ctx) : nothing}
    </div>`;
  }
}

/** A banner (also used for action errors and invalid results). */
export function renderBanner(
  b: Record<string, unknown>,
  ctx: BuiElement<unknown>['ctx'],
): TemplateResult {
  const tone = enumOr(b.tone, TONES, 'neutral');
  const role = tone === 'danger' || tone === 'warning' ? 'alert' : 'status';
  const button: unknown = b.button;
  return html`<div class=${cn('alert', toneClass('alert', tone), `tone-${tone}`)} role=${role}>
    ${iconSvg(TONE_ICON[tone])}
    <div class="alert-body">
      ${typeof b.title === 'string' ? html`<strong class="alert-title">${b.title}</strong>` : nothing}
      <span class="alert-description">${str(b.text)}</span>
    </div>
    ${isObject(button) ? renderComponent({ ...button, type: 'button' }, ctx) : nothing}
  </div>`;
}

export class BuiBanner extends BuiElement<ComponentOf<'banner'>> {
  override render() {
    return renderBanner(this.node as unknown as Record<string, unknown>, this.ctx);
  }
}
