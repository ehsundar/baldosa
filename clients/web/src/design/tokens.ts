/**
 * Baldosa design system: tokens (docs/15-design-system.md §2).
 *
 * The only place colours, radii, spacing, type, elevation and motion are defined. Components
 * (`components.ts`) and screens use these custom properties and never hard-code values. Brand inputs
 * from `GET /v1/ui/theme` arrive as `--ds-brand-accent`, `--ds-brand-accent-dark` and
 * `--ds-brand-radius` (set by `applyTheme`); everything else derives from them. Dark mode follows the
 * system.
 *
 * Brand palette (named after the tiles Baldosa is named for):
 *
 * | Token | Light | Dark | Use |
 * |---|---|---|---|
 * | `--ds-cobalt` | #2B4FD8 | #8FA8FF | azulejo blue: the accent (primary buttons, selection, focus) |
 * | `--ds-saffron` | #C98A12 | #F0A830 | coins |
 * | `--ds-grout` | #0B0D12 | #0B0D12 | the wall behind the tiles, and shell chrome over it |
 * | `--ds-glaze` | #F7F8FB | #181A20 | the glass tint |
 *
 * The server theme may override the accent (`accent`, `accent_dark`); it ships cobalt.
 *
 * The look: frosted glass floating over the wall. Panels are translucent so the tile colours show
 * through; inner surfaces are tints of the foreground rather than opaque greys; corners are round and
 * controls are pills.
 */
import { css } from 'lit';

export const tokens = css`
  :host {
    /* Brand palette. */
    --ds-cobalt: #2b4fd8;
    --ds-saffron: #c98a12;
    --ds-grout: #0b0d12;
    --ds-glaze: 247 248 251;

    /* Roles. The accent comes from the server theme and defaults to cobalt. */
    --ds-accent: var(--ds-brand-accent, var(--ds-cobalt));
    --ds-on-accent: #ffffff;
    --ds-coin: var(--ds-saffron);

    /* Text and fills (light). Fills are tints, so they sit well on glass. */
    --ds-fg: #14161b;
    --ds-fg-muted: #5b616e;
    --ds-fill: rgb(20 22 27 / 5%);
    --ds-fill-strong: rgb(20 22 27 / 9%);
    --ds-separator: rgb(20 22 27 / 9%);
    --ds-positive: #2f9e44;
    --ds-warning: #b35c00;
    --ds-danger: #c92a2a;
    --ds-info: #1971c2;

    /* Glass. */
    --ds-glass: rgb(var(--ds-glaze) / 72%);
    --ds-glass-strong: rgb(var(--ds-glaze) / 90%);
    --ds-glass-edge: rgb(255 255 255 / 70%);
    --ds-glass-blur: blur(28px) saturate(1.8);
    --ds-scrim: rgb(0 0 0 / 35%);

    /* Elevation. */
    --ds-elevation-1: 0 4px 12px -4px rgb(0 0 0 / 25%);
    --ds-elevation-2: 0 12px 32px -8px rgb(0 0 0 / 40%);
    --ds-elevation-3: 0 24px 60px -12px rgb(0 0 0 / 35%);

    /* Shape. The brand radius is the control radius; the rest scale from it. */
    --ds-radius: calc(var(--ds-brand-radius, 12) * 1px);
    --ds-radius-sm: calc(var(--ds-radius) * 0.6);
    --ds-radius-md: calc(var(--ds-radius) + 6px);
    --ds-radius-lg: calc(var(--ds-radius) + 16px);
    --ds-radius-pill: 999px;

    /* Space (4-point scale). */
    --ds-space-0: 0;
    --ds-space-1: 0.25rem;
    --ds-space-2: 0.5rem;
    --ds-space-3: 0.75rem;
    --ds-space-4: 1rem;
    --ds-space-5: 1.25rem;
    --ds-space-6: 2rem;

    /* Type. Rounded display face where the platform has one (Apple: SF Pro Rounded). */
    --ds-font: system-ui, -apple-system, 'Segoe UI', sans-serif;
    --ds-font-display:
      ui-rounded, 'SF Pro Rounded', system-ui, -apple-system, 'Segoe UI', sans-serif;
    --ds-font-mono: ui-monospace, 'SF Mono', Menlo, monospace;
    --ds-text-xs: 0.8125rem;
    --ds-text-sm: 0.875rem;
    --ds-text-md: 1rem;
    --ds-text-lg: 1.0625rem;
    --ds-text-xl: 1.25rem;
    --ds-text-2xl: 1.5rem;

    /* Sizes. */
    --ds-hit: 2.75rem;
    --ds-control: 3rem;
    /* Room the floating tab bar takes at the bottom (bar + its margin), for things floating above it. */
    --ds-tab-bar-clearance: 5.25rem;

    /* Motion. */
    --ds-ease: cubic-bezier(0.2, 0.9, 0.3, 1);
    --ds-fast: 120ms;
    --ds-slow: 260ms;

    color-scheme: light dark;
    font: var(--ds-text-md) / 1.45 var(--ds-font);
    color: var(--ds-fg);
    -webkit-font-smoothing: antialiased;
  }
  @media (prefers-color-scheme: dark) {
    :host {
      --ds-cobalt: #8fa8ff;
      --ds-saffron: #f0a830;
      --ds-glaze: 24 26 32;
      --ds-accent: var(--ds-brand-accent-dark, var(--ds-brand-accent, var(--ds-cobalt)));
      /* The dark-mode accent is light, so text on it is dark (WCAG AA). */
      --ds-on-accent: #0b1240;
      --ds-fg: #eceef2;
      --ds-fg-muted: #a2a8b4;
      --ds-fill: rgb(255 255 255 / 6%);
      --ds-fill-strong: rgb(255 255 255 / 11%);
      --ds-separator: rgb(255 255 255 / 9%);
      --ds-positive: #69db7c;
      --ds-warning: #ffc078;
      --ds-danger: #ff8787;
      --ds-info: #74c0fc;
      --ds-glass: rgb(var(--ds-glaze) / 62%);
      --ds-glass-strong: rgb(var(--ds-glaze) / 86%);
      --ds-glass-edge: rgb(255 255 255 / 12%);
      --ds-scrim: rgb(0 0 0 / 45%);
      --ds-elevation-3: 0 24px 60px -12px rgb(0 0 0 / 60%);
    }
  }
`;
