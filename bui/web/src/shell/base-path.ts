/**
 * Every app lives under a path on the platform origin (`/todos/`, ADR-0017), Vite's `base`. Routes
 * are paths *inside* the app (`/todos`, `/me`), so these strip the base from `location` and add it back
 * for history and links.
 */

/** `/todos/` → `/todos`; `/` → ``. */
export function normaliseBase(base: string | undefined): string {
  const trimmed = (base ?? '/').trim().replace(/\/+$/, '');
  return trimmed === '' || trimmed === '.' ? '' : trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
}

/** The route for a browser path: `/todos/todos` → `/todos`; `/todos` → `/`. */
export function stripBase(pathname: string, base: string): string {
  if (base === '') return pathname;
  if (pathname === base) return '/';
  return pathname.startsWith(`${base}/`) ? pathname.slice(base.length) : pathname;
}

/** The browser URL for a route: `/todos?x=1` → `/todos/todos?x=1`. Other URLs pass through. */
export function withBase(url: string, base: string): string {
  if (base === '' || !url.startsWith('/') || url.startsWith('//')) return url;
  return url === '/' ? `${base}/` : base + url;
}
