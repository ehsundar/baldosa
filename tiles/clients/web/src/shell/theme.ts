/**
 * Brand tokens from `GET /v1/ui/theme` (bui/docs/server-driven-ui.md §7). The last theme is kept in
 * `localStorage` so the next start renders with it at once; a fetched theme replaces it when its
 * `version` differs. `@ehsandar/bui`'s `useThemeStyle` applies it.
 */
import { isTheme, type Theme } from '@ehsandar/bui';

/** Used until the first theme arrives (and if the API cannot be reached). */
export const DEFAULT_THEME: Theme = {
  bui: '1.0',
  version: 0,
  accent: '#2B4FD8',
  accent_dark: '#8FA8FF',
  corner_radius_dp: 12,
  coin: { symbol: '¢', name_singular: 'coin', name_plural: 'coins' },
};

const STORAGE_KEY = 'baldosa.theme';

export function storedTheme(storage: Pick<Storage, 'getItem'> | null): Theme | null {
  try {
    const raw = storage?.getItem(STORAGE_KEY);
    const doc: unknown = raw ? JSON.parse(raw) : null;
    return isTheme(doc) ? doc : null;
  } catch {
    return null;
  }
}

export function storeTheme(storage: Pick<Storage, 'setItem'> | null, theme: Theme): void {
  try {
    storage?.setItem(STORAGE_KEY, JSON.stringify(theme));
  } catch {
    // Private mode or quota: the theme is simply fetched again next time.
  }
}
