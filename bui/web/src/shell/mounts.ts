/**
 * Mounts: one shell drawing the screens of several apps (the admin site, ADR-0024). A mount says that
 * routes under `prefix` (`/baldosa`) are another app's routes under `target` (`/admin`), fetched from
 * that app's API. Screens never know they are mounted: their routes (`/admin/users`) are translated
 * on the way out (`/baldosa/users`) and on the way in, and routes outside `target` open in the app
 * itself.
 */

export interface Mount {
  /** The app's id at the identity service (`baldosa`). */
  readonly id: string;
  /** Where its routes live in this shell: `/baldosa`. */
  readonly prefix: string;
  /** What `prefix` stands for in the app's own routes: `/admin`. */
  readonly target: string;
  /** The app's API through the gateway: `/baldosa/api`. */
  readonly apiBaseUrl: string;
  /** Where the app itself lives on the origin (`/baldosa`): routes outside `target` open there. */
  readonly appPath: string;
}

/** `route` is `prefix` itself or below it (`/a` covers `/a`, `/a/b`, `/a?x`, not `/ab`). */
function under(route: string, prefix: string): string | null {
  if (!route.startsWith(prefix)) return null;
  const rest = route.slice(prefix.length);
  return rest === '' || rest.startsWith('/') || rest.startsWith('?') ? rest : null;
}

/** The mount a shell route belongs to (the longest prefix wins), or `null`. */
export function mountOf(mounts: readonly Mount[], route: string): Mount | null {
  let best: Mount | null = null;
  for (const m of mounts) {
    if (under(route, m.prefix) !== null && (best === null || m.prefix.length > best.prefix.length))
      best = m;
  }
  return best;
}

/** A shell route as the app knows it: `/baldosa/users?q=a` → `/admin/users?q=a`. */
export function inward(mount: Mount, route: string): string {
  const rest = under(route, mount.prefix);
  return rest === null ? route : mount.target + rest;
}

/** An app route as the shell shows it (`/admin/users` → `/baldosa/users`); `null` outside the mount. */
export function outward(mount: Mount, appRoute: string): string | null {
  const rest = under(appRoute, mount.target);
  return rest === null ? null : mount.prefix + rest;
}

/** The URL of an app route outside the mount, in the app itself: `/tile/1/2` → `/baldosa/tile/1/2`. */
export function inApp(mount: Mount, appRoute: string): string {
  return mount.appPath.replace(/\/+$/, '') + appRoute;
}
