/**
 * Baldosa UI: tokens (docs/15-design-system.md §2).
 *
 * The shadcn/ui token set (its `neutral` base colour, Tailwind v4 scales), so anyone who knows shadcn
 * reads these as-is, plus a few Baldosa roles (`--brand`, `--coin`, the tones, `--wall`). The only
 * place colours, radii, spacing, type, shadows and motion are defined: components (`./*.ts`) and
 * screens use these custom properties and never hard-code values.
 *
 * Brand inputs from `GET /v1/ui/theme` arrive as `--brand-accent`, `--brand-accent-dark` and
 * `--brand-radius` (set by `applyTheme`). Dark mode follows the system.
 */
import { css } from 'lit';

export const tokens = css`
  :host {
    /* shadcn/ui colour roles (neutral). */
    --background: oklch(1 0 0);
    --foreground: oklch(0.145 0 0);
    --card: oklch(1 0 0);
    --card-foreground: oklch(0.145 0 0);
    --popover: oklch(1 0 0);
    --popover-foreground: oklch(0.145 0 0);
    --primary: oklch(0.205 0 0);
    --primary-foreground: oklch(0.985 0 0);
    --secondary: oklch(0.97 0 0);
    --secondary-foreground: oklch(0.205 0 0);
    --muted: oklch(0.97 0 0);
    --muted-foreground: oklch(0.556 0 0);
    --accent: oklch(0.97 0 0);
    --accent-foreground: oklch(0.205 0 0);
    --destructive: oklch(0.577 0.245 27.325);
    --destructive-foreground: oklch(0.985 0 0);
    --border: oklch(0.922 0 0);
    --input: oklch(0.922 0 0);
    --ring: oklch(0.708 0 0);
    --overlay: oklch(0 0 0 / 50%);

    /* Baldosa roles. The brand colour comes from the server theme (cobalt by default). */
    --brand: var(--brand-accent, #2b4fd8);
    --brand-foreground: oklch(0.985 0 0);
    --coin: oklch(0.666 0.157 70);
    --success: oklch(0.527 0.154 150.069);
    --warning: oklch(0.555 0.163 48.998);
    --info: oklch(0.546 0.245 262.881);
    /* The wall behind the tiles (zinc-950); matches the WebGL clear colour family. */
    --wall: oklch(0.141 0.005 285.823);

    /* Shape (shadcn: --radius and its derived steps). The server's corner radius is the base. */
    --radius: calc(var(--brand-radius, 10) * 1px);
    --radius-sm: calc(var(--radius) - 4px);
    --radius-md: calc(var(--radius) - 2px);
    --radius-lg: var(--radius);
    --radius-xl: calc(var(--radius) + 4px);
    --radius-full: 9999px;

    /* Space: the Tailwind v4 unit. Components use calc(var(--spacing) * n). */
    --spacing: 0.25rem;

    /* Type (Tailwind defaults; no web fonts are downloaded). */
    --font-sans:
      ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif, 'Apple Color Emoji',
      'Segoe UI Emoji';
    --font-mono: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
    --text-xs: 0.75rem;
    --text-sm: 0.875rem;
    --text-base: 1rem;
    --text-lg: 1.125rem;
    --text-xl: 1.25rem;
    --text-2xl: 1.5rem;

    /* Shadows (Tailwind v4). */
    --shadow-xs: 0 1px 2px 0 rgb(0 0 0 / 5%);
    --shadow-sm: 0 1px 3px 0 rgb(0 0 0 / 10%), 0 1px 2px -1px rgb(0 0 0 / 10%);
    --shadow-md: 0 4px 6px -1px rgb(0 0 0 / 10%), 0 2px 4px -2px rgb(0 0 0 / 10%);
    --shadow-lg: 0 10px 15px -3px rgb(0 0 0 / 10%), 0 4px 6px -4px rgb(0 0 0 / 10%);
    --shadow-xl: 0 20px 25px -5px rgb(0 0 0 / 10%), 0 8px 10px -6px rgb(0 0 0 / 10%);

    /* Sizes. Controls follow shadcn (h-9); on touch screens they grow to the 44 px hit target. */
    --control-sm: 2rem;
    --control: 2.25rem;
    --control-lg: 2.5rem;
    --hit: 2.75rem;
    /* Side panel width; the tab bar centres in the space left of it. */
    --panel-width: 26rem;
    /* Room the floating tab bar takes at the bottom (bar + its margin), for toasts above it. */
    --tab-bar-clearance: 5rem;

    /* Motion. */
    --ease-out: cubic-bezier(0, 0, 0.2, 1);
    --ease-in-out: cubic-bezier(0.4, 0, 0.2, 1);
    --duration-fast: 150ms;
    --duration-slow: 250ms;

    color-scheme: light dark;
    font: var(--text-base) / 1.5 var(--font-sans);
    color: var(--foreground);
    -webkit-font-smoothing: antialiased;
  }
  @media (pointer: coarse) {
    :host {
      --control: var(--hit);
      --control-lg: 3rem;
    }
  }
  @media (prefers-color-scheme: dark) {
    :host {
      --background: oklch(0.145 0 0);
      --foreground: oklch(0.985 0 0);
      --card: oklch(0.205 0 0);
      --card-foreground: oklch(0.985 0 0);
      --popover: oklch(0.205 0 0);
      --popover-foreground: oklch(0.985 0 0);
      --primary: oklch(0.922 0 0);
      --primary-foreground: oklch(0.205 0 0);
      --secondary: oklch(0.269 0 0);
      --secondary-foreground: oklch(0.985 0 0);
      --muted: oklch(0.269 0 0);
      --muted-foreground: oklch(0.708 0 0);
      --accent: oklch(0.269 0 0);
      --accent-foreground: oklch(0.985 0 0);
      --destructive: oklch(0.704 0.191 22.216);
      --border: oklch(1 0 0 / 10%);
      --input: oklch(1 0 0 / 15%);
      --ring: oklch(0.556 0 0);
      --overlay: oklch(0 0 0 / 60%);

      --brand: var(--brand-accent-dark, var(--brand-accent, #8fa8ff));
      /* The dark-mode brand colour is light, so text on it is dark (WCAG AA). */
      --brand-foreground: oklch(0.205 0 0);
      --coin: oklch(0.795 0.162 70);
      --success: oklch(0.792 0.209 151.711);
      --warning: oklch(0.837 0.128 66.29);
      --info: oklch(0.707 0.165 254.624);
    }
  }
`;
