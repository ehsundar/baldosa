/**
 * Maps a component object to its element (docs/12-server-driven-ui.md §4.2) and applies the §9
 * fallback rules: an unknown `type` (or a `native` island this client does not implement) renders the
 * component's `fallback`, else the "Update the app to see this." placeholder. Never throws.
 */
import { html, nothing, type TemplateResult } from 'lit';
import type { RenderContext } from './host';
import { COMPONENT_TYPES, isObject, type Component } from './types';

type Out = TemplateResult | typeof nothing;

function fallbackOf(node: Record<string, unknown>, ctx: RenderContext, depth: number): Out {
  // Fallbacks are core components only; a nested `native` (or another unknown) still resolves.
  if (isObject(node.fallback) && depth < 4) return renderNode(node.fallback, ctx, depth + 1);
  return html`<bui-placeholder></bui-placeholder>`;
}

function renderNode(node: unknown, ctx: RenderContext, depth: number): Out {
  if (!isObject(node) || typeof node.type !== 'string') return nothing;
  if (!COMPONENT_TYPES.has(node.type)) return fallbackOf(node, ctx, depth);
  const c = node as Component;
  switch (c.type) {
    case 'vstack':
      return html`<bui-vstack .node=${c} .ctx=${ctx}></bui-vstack>`;
    case 'hstack':
      return html`<bui-hstack .node=${c} .ctx=${ctx}></bui-hstack>`;
    case 'section':
      return html`<bui-section .node=${c} .ctx=${ctx}></bui-section>`;
    case 'list':
      return html`<bui-list .node=${c} .ctx=${ctx}></bui-list>`;
    case 'row':
      return html`<bui-row .node=${c} .ctx=${ctx}></bui-row>`;
    case 'spacer':
      return html`<bui-spacer .node=${c} .ctx=${ctx}></bui-spacer>`;
    case 'divider':
      return html`<bui-divider .node=${c} .ctx=${ctx}></bui-divider>`;
    case 'card':
      return html`<bui-card .node=${c} .ctx=${ctx}></bui-card>`;
    case 'text':
      return html`<bui-text .node=${c} .ctx=${ctx}></bui-text>`;
    case 'rich_text':
      return html`<bui-rich-text .node=${c} .ctx=${ctx}></bui-rich-text>`;
    case 'image':
      return html`<bui-image .node=${c} .ctx=${ctx}></bui-image>`;
    case 'badge':
      return html`<bui-badge .node=${c} .ctx=${ctx}></bui-badge>`;
    case 'avatar':
      return html`<bui-avatar .node=${c} .ctx=${ctx}></bui-avatar>`;
    case 'key_value':
      return html`<bui-key-value .node=${c} .ctx=${ctx}></bui-key-value>`;
    case 'coin_amount':
      return html`<bui-coin-amount .node=${c} .ctx=${ctx}></bui-coin-amount>`;
    case 'colour_swatch':
      return html`<bui-colour-swatch .node=${c} .ctx=${ctx}></bui-colour-swatch>`;
    case 'empty_state':
      return html`<bui-empty-state .node=${c} .ctx=${ctx}></bui-empty-state>`;
    case 'banner':
      return html`<bui-banner .node=${c} .ctx=${ctx}></bui-banner>`;
    case 'text_field':
      return html`<bui-text-field .node=${c} .ctx=${ctx}></bui-text-field>`;
    case 'text_area':
      return html`<bui-text-area .node=${c} .ctx=${ctx}></bui-text-area>`;
    case 'choice':
      return html`<bui-choice .node=${c} .ctx=${ctx}></bui-choice>`;
    case 'toggle':
      return html`<bui-toggle .node=${c} .ctx=${ctx}></bui-toggle>`;
    case 'stepper':
      return html`<bui-stepper .node=${c} .ctx=${ctx}></bui-stepper>`;
    case 'hidden':
      return html`<bui-hidden .node=${c} .ctx=${ctx}></bui-hidden>`;
    case 'button':
      return html`<bui-button .node=${c} .ctx=${ctx}></bui-button>`;
    case 'icon_button':
      return html`<bui-icon-button .node=${c} .ctx=${ctx}></bui-icon-button>`;
    case 'link':
      return html`<bui-link .node=${c} .ctx=${ctx}></bui-link>`;
    case 'form':
      return html`<bui-form .node=${c} .ctx=${ctx}></bui-form>`;
    case 'native': {
      const island = typeof c.island === 'string' ? ctx.islands.get(c.island) : undefined;
      const rendered = island?.(c, ctx) ?? null;
      if (rendered)
        return html`<bui-native .node=${c} .ctx=${ctx} .content=${rendered}></bui-native>`;
      return fallbackOf(c, ctx, depth);
    }
    default:
      // Components newer than this client's BUI 1.0 (the server rewrites them for 1.0 clients).
      return fallbackOf(node, ctx, depth);
  }
}

export function renderComponent(node: unknown, ctx: RenderContext): Out {
  return renderNode(node, ctx, 0);
}

export function renderChildren(children: unknown, ctx: RenderContext): Out[] {
  return Array.isArray(children) ? children.map((c) => renderComponent(c, ctx)) : [];
}
