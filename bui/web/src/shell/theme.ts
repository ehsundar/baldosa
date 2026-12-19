/**
 * The server theme's brand tokens (`GET /v1/ui/theme`, bui/docs/server-driven-ui.md §7) as CSS: the
 * accent becomes `--brand` (light and dark), the corner radius `--radius`.
 */
import { useEffect } from 'react';
import { safeColour } from '../protocol/format';
import { DEFAULT_THEME, type Theme } from '../protocol/types';

/** The CSS for a theme; unsafe values fall back to the defaults (they never reach CSS as given). */
export function themeCss(theme: Theme): string {
  const accent = safeColour(theme.accent) ?? DEFAULT_THEME.accent;
  const dark = safeColour(theme.accent_dark) ?? accent;
  const radius = Number.isInteger(theme.corner_radius_dp)
    ? Math.min(Math.max(theme.corner_radius_dp, 0), 32)
    : DEFAULT_THEME.corner_radius_dp;
  return (
    // `--brand-light` stays the light accent in dark mode: documents drawn as paper use it.
    `:root{--brand:${accent};--brand-light:${accent};--radius:${radius}px}` +
    `@media (prefers-color-scheme: dark){:root:not(.light){--brand:${dark}}}`
  );
}

/** Applies `theme` to the document while mounted (the default theme adds nothing). */
export function useThemeStyle(theme: Theme): void {
  useEffect(() => {
    if (theme === DEFAULT_THEME) return undefined;
    const style = document.createElement('style');
    style.dataset.bui = 'theme';
    style.textContent = themeCss(theme);
    document.head.append(style);
    return () => {
      style.remove();
    };
  }, [theme]);
}
