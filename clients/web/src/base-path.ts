/**
 * The web app lives under a path on the platform origin (`/baldosa/`, ADR-0017), set by Vite's `base`.
 * The shell routes on paths *inside* the app (`/@3,4`, `/me`), so these adapters strip the base when
 * reading `location` and add it back when writing history.
 */

/** `import.meta.env.BASE_URL` without its trailing slash: `/baldosa`, or `` at the root. */
export function normaliseBase(base: string | undefined): string {
  const trimmed = (base ?? '/').trim().replace(/\/+$/, '');
  return trimmed === '' || trimmed === '.' ? '' : trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
}

export const BASE_PATH: string = normaliseBase(import.meta.env.BASE_URL);

/** The app path for a browser path: `/baldosa/@3,4` → `/@3,4`; `/baldosa` → `/`. */
export function stripBase(pathname: string, base: string = BASE_PATH): string {
  if (base === '') return pathname;
  if (pathname === base) return '/';
  return pathname.startsWith(`${base}/`) ? pathname.slice(base.length) : pathname;
}

/** The browser URL for an app path or route: `/me?x=1` → `/baldosa/me?x=1`. Other URLs pass through. */
export function withBase(url: string, base: string = BASE_PATH): string {
  if (base === '' || !url.startsWith('/') || url.startsWith('//')) return url;
  return url === '/' ? `${base}/` : base + url;
}

/** `location`, seen from inside the app. Reads are live. */
export function scopedLocation(
  loc: Pick<Location, 'pathname' | 'search' | 'hash'>,
  base: string = BASE_PATH,
): Pick<Location, 'pathname' | 'search' | 'hash'> {
  return {
    get pathname() {
      return stripBase(loc.pathname, base);
    },
    get search() {
      return loc.search;
    },
    get hash() {
      return loc.hash;
    },
  };
}

/** `history`, writing app paths under the base. */
export function scopedHistory(
  h: Pick<History, 'pushState' | 'replaceState' | 'back' | 'state'>,
  base: string = BASE_PATH,
): Pick<History, 'pushState' | 'replaceState' | 'back' | 'state'> {
  return {
    get state(): unknown {
      return h.state as unknown;
    },
    pushState(data: unknown, unused: string, url?: string | URL | null) {
      h.pushState(data, unused, typeof url === 'string' ? withBase(url, base) : url);
    },
    replaceState(data: unknown, unused: string, url?: string | URL | null) {
      h.replaceState(data, unused, typeof url === 'string' ? withBase(url, base) : url);
    },
    back() {
      h.back();
    },
  };
}
