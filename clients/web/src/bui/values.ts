/**
 * Shared renderers for typed values (§11), coins, avatars and media URLs.
 */
import { html, nothing, type TemplateResult } from 'lit';
import { styleMap } from 'lit/directives/style-map.js';
import type { DisplayValue } from '../gen/bui';
import {
  formatCoins,
  formatDateTime,
  formatNumber,
  initials,
  safeColour,
  type DateStyle,
} from './format';
import type { Theme } from './types';
import { enumOr, isObject, num, str } from './types';

/** Local hosts whose plain-`http` media is allowed (local MinIO, docs/12 §10). */
const LOCAL_HOSTS = new Set(['localhost', '127.0.0.1', '[::1]']);

/** `host:port` of a plain-`http` CDN named by `/v1/config` (local MinIO reached over a LAN). */
let configuredHttpCdnHost: string | null = null;

/**
 * Allows plain-`http` media from the CDN in `/v1/config` `cdn_base_url`, like the server's own
 * document policy (only that host, and only when the config itself says `http`). Production
 * refuses an `http` CDN at start-up, so there this never widens anything.
 */
export function allowConfiguredCdn(cdnBaseUrl: string): void {
  try {
    const u = new URL(cdnBaseUrl);
    configuredHttpCdnHost = u.protocol === 'http:' ? u.host : null;
  } catch {
    configuredHttpCdnHost = null;
  }
}

/**
 * A media URL safe to load: `https`, or `http` on a local host or on the configured `http` CDN host.
 * Anything else is dropped.
 */
export function safeMediaUrl(url: unknown): string | null {
  if (typeof url !== 'string') return null;
  try {
    const u = new URL(url);
    if (u.protocol === 'https:') return u.href;
    if (u.protocol === 'http:' && (LOCAL_HOSTS.has(u.hostname) || u.host === configuredHttpCdnHost))
      return u.href;
  } catch {
    // fall through
  }
  return null;
}

export function coins(amount: number, theme: Theme, signed: boolean): TemplateResult {
  const f = formatCoins(amount, theme.coin, signed);
  return html`<span class="coins"
    ><span aria-hidden="true">${f.text}</span><span class="sr-only">${f.label}</span></span
  >`;
}

export function swatch(colour: string): TemplateResult {
  return html`<span
    class="swatch"
    aria-hidden="true"
    style=${styleMap({ backgroundColor: colour })}
  ></span>`;
}

/**
 * A typed value formatted natively; unknown kinds fall back to their `value` as text. `signedCoins`
 * shows `+` / `−` on coin amounts (row trailing values, e.g. a transaction history).
 */
export function displayValue(
  v: unknown,
  theme: Theme,
  signedCoins = false,
): TemplateResult | typeof nothing {
  if (!isObject(v)) return nothing;
  const d = v as DisplayValue;
  switch (d.type) {
    case 'text':
      return html`${str(d.value)}`;
    case 'number':
      return html`${formatNumber(num(d.value))}`;
    case 'coins':
      return coins(num(d.value), theme, signedCoins);
    case 'datetime': {
      const style = enumOr<DateStyle>(d.style, ['date', 'date_time', 'relative'], 'date_time');
      return html`<time datetime=${str(d.value)}>${formatDateTime(str(d.value), style)}</time>`;
    }
    case 'colour': {
      const c = safeColour(d.value);
      return c ? html`<span class="colour-value">${swatch(c)}${c}</span>` : nothing;
    }
    default:
      return typeof (v as { value?: unknown }).value === 'string'
        ? html`${(v as { value: string }).value}`
        : nothing;
  }
}

export type AvatarSize = 'small' | 'medium' | 'large';

/** A picture or initials; the name is the accessible label. */
export function avatar(name: string, url: unknown, size: AvatarSize): TemplateResult {
  const src = safeMediaUrl(url);
  return html`<span class="avatar ${size}" role="img" aria-label=${name}
    >${
      src
        ? html`<img src=${src} alt="" loading="lazy" decoding="async" />`
        : html`<span aria-hidden="true">${initials(name)}</span>`
    }</span
  >`;
}
