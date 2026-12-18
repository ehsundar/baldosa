/**
 * The admin site (ADR-0024, admin/docs/admin.md): one shell that draws every app's admin section.
 *
 * 1. `GET {registry}` (identity: `/auth/admin/apps`) lists the apps registered on the platform.
 * 2. `GET {app api}/v1/admin` asks each app for its section as this person may see it
 *    (`bui_server::admin`): 200 is a section, 401/403/404 is none, anything else is an app that is
 *    down, shown as offline.
 * 3. Each section becomes a mount (`/<app>` → the app's `/admin` routes) and a group of the navigation.
 *
 * Nothing about an app is written here: an app that stops answering goes offline, and an app removed
 * from the identity service's registry disappears.
 */
import { useEffect, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { LogIn, LogOut } from 'lucide-react';
import { Button } from '../components/ui/button';
import { Skeleton } from '../components/ui/skeleton';
import { isRoute } from '../protocol/api';
import { BuiApp, type NavItem } from '../shell/app';
import { normaliseBase } from '../shell/base-path';
import { outward, type Mount } from '../shell/mounts';

export interface AdminConfig {
  /** The site's path on the origin, normally `import.meta.env.BASE_URL` (`/admin/`). */
  readonly basePath: string;
  /** Sent as `Baldosa-Client: web/<version>`. */
  readonly version: string;
  /** Shown in the chrome. Default `Admin`. */
  readonly name?: string;
  /** The site's id at the identity service (sign-in). Default `platform`. */
  readonly appId?: string;
  /** The app registry. Default `/auth/admin/apps`. */
  readonly registryUrl?: string;
  /** Origin path of the identity service. Default `/auth`. */
  readonly authPath?: string;
  readonly fetchFn?: typeof fetch;
}

/** An app in the registry. */
export interface RegisteredApp {
  readonly id: string;
  readonly name: string;
  /** Where the app lives on the origin (`/baldosa`). */
  readonly path: string;
  /** Its API through the gateway (`/baldosa/api`). */
  readonly api: string;
}

/** What an app answers at `GET /v1/admin`. */
export interface Section {
  readonly app: string;
  readonly name: string;
  readonly icon: string;
  readonly home: string;
  readonly entries: readonly { label: string; route: string; icon: string }[];
}

/** One app's answer: its section, none for this person, or offline. */
export type Probe =
  | { readonly app: RegisteredApp; readonly kind: 'section'; readonly section: Section }
  | { readonly app: RegisteredApp; readonly kind: 'none' }
  | { readonly app: RegisteredApp; readonly kind: 'offline' };

const ID = /^[a-z0-9-]{1,64}$/;
const str = (v: unknown): v is string => typeof v === 'string';

export function parseRegistry(body: unknown): RegisteredApp[] {
  const apps = (body as { apps?: unknown } | null)?.apps;
  if (!Array.isArray(apps)) return [];
  return apps.flatMap((a: unknown) => {
    const { id, name, path, api } = (a ?? {}) as Record<string, unknown>;
    return str(id) && ID.test(id) && str(name) && isRoute(path) && isRoute(api)
      ? [{ id, name, path, api }]
      : [];
  });
}

export function parseSection(body: unknown): Section | null {
  const b = (body ?? {}) as Record<string, unknown>;
  if (!str(b.app) || !str(b.name) || !str(b.icon) || !isRoute(b.home) || !Array.isArray(b.entries))
    return null;
  const entries = b.entries.flatMap((e: unknown) => {
    const { label, route, icon } = (e ?? {}) as Record<string, unknown>;
    return str(label) && isRoute(route) && str(icon) ? [{ label, route, icon }] : [];
  });
  return { app: b.app, name: b.name, icon: b.icon, home: b.home, entries };
}

export function mountFor(app: RegisteredApp): Mount {
  return {
    id: app.id,
    prefix: `/${app.id}`,
    target: '/admin',
    apiBaseUrl: app.api,
    appPath: app.path,
  };
}

/** The navigation for the probes, in registry order: a group per app. */
export function navFor(probes: readonly Probe[]): NavItem[] {
  return probes.flatMap((p): NavItem[] => {
    const mount = mountFor(p.app);
    if (p.kind === 'offline')
      return [
        {
          label: p.app.name,
          route: mount.prefix,
          icon: 'warning',
          group: p.app.name,
          note: 'Offline',
        },
      ];
    if (p.kind === 'none') return [];
    const s = p.section;
    const entries = s.entries.length
      ? s.entries
      : [{ label: 'Overview', route: s.home, icon: s.icon }];
    return entries.flatMap((e) => {
      const route = outward(mount, e.route);
      return route ? [{ label: e.label, route, icon: e.icon, group: s.name }] : [];
    });
  });
}

/** Asks one app for its section. */
export async function probe(app: RegisteredApp, fetchFn: typeof fetch): Promise<Probe> {
  try {
    const res = await fetchFn(`${app.api.replace(/\/+$/, '')}/v1/admin`, {
      credentials: 'include',
      headers: { Accept: 'application/json' },
    });
    if ([401, 403, 404].includes(res.status)) return { app, kind: 'none' };
    if (!res.ok) return { app, kind: 'offline' };
    const section = parseSection(await res.json());
    return section ? { app, kind: 'section', section } : { app, kind: 'offline' };
  } catch {
    return { app, kind: 'offline' };
  }
}

type State =
  | { readonly kind: 'loading' }
  | { readonly kind: 'signed_out' }
  | { readonly kind: 'failed' }
  | { readonly kind: 'ready'; readonly probes: readonly Probe[] };

/** Mounts the admin site into `element` (default `#app`). */
export function createAdminApp(config: AdminConfig, element?: HTMLElement | null): void {
  const el = element ?? document.getElementById('app');
  if (!el) throw new Error('createAdminApp: no element to mount into (#app).');
  createRoot(el).render(<AdminApp config={config} />);
}

export function AdminApp({ config }: { config: AdminConfig }) {
  const [state, setState] = useState<State>({ kind: 'loading' });
  const fetchFn = config.fetchFn ?? globalThis.fetch.bind(globalThis);
  const authPath = config.authPath ?? '/auth';
  const appId = config.appId ?? 'platform';
  const name = config.name ?? 'Admin';

  useEffect(() => {
    const ctl = new AbortController();
    const live = () => !ctl.signal.aborted;
    void (async () => {
      try {
        const res = await fetchFn(config.registryUrl ?? `${authPath}/admin/apps`, {
          credentials: 'include',
          headers: { Accept: 'application/json' },
        });
        if (res.status === 401) {
          if (live()) setState({ kind: 'signed_out' });
          return;
        }
        if (!res.ok) throw new Error(`registry: ${res.status}`);
        const apps = parseRegistry(await res.json());
        const probes = await Promise.all(apps.map((a) => probe(a, fetchFn)));
        if (live()) setState({ kind: 'ready', probes });
      } catch {
        if (live()) setState({ kind: 'failed' });
      }
    })();
    return () => {
      ctl.abort();
    };
    // Once: a change of access shows on the next load.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const signIn = () => {
    location.assign(
      `${authPath}/login?app=${encodeURIComponent(appId)}&return_to=${encodeURIComponent(location.pathname + location.search)}`,
    );
  };
  const signOut = async () => {
    await fetchFn(`${authPath}/logout`, {
      method: 'POST',
      credentials: 'include',
      headers: { Accept: 'application/json' },
    }).catch(() => undefined);
    location.assign('/');
  };

  switch (state.kind) {
    case 'loading':
      return (
        <div className="mx-auto flex max-w-2xl flex-col gap-4 p-8" aria-busy="true">
          <Skeleton className="h-7 w-1/3" />
          <Skeleton className="h-24 w-full" />
        </div>
      );
    case 'signed_out':
      return (
        <Notice title="Sign in to continue" message="The admin site needs you to be signed in.">
          <Button onClick={signIn}>
            <LogIn />
            Sign in
          </Button>
        </Notice>
      );
    case 'failed':
      return (
        <Notice title="Couldn’t load the admin site" message="Check your connection and try again.">
          <Button
            variant="outline"
            onClick={() => {
              location.reload();
            }}
          >
            Try again
          </Button>
        </Notice>
      );
    case 'ready': {
      const nav = navFor(state.probes);
      const shown = state.probes.filter((p) => p.kind !== 'none');
      const first = nav.find((n) => !n.note) ?? nav[0];
      if (!first)
        return (
          <Notice
            title="Nothing to administer"
            message="Your account has no admin access to any app. Ask an admin for a role."
          >
            <Button variant="outline" onClick={() => void signOut()}>
              <LogOut />
              Sign out
            </Button>
          </Notice>
        );
      return (
        <BuiApp
          config={{
            appId,
            name,
            basePath: normaliseBase(config.basePath),
            apiBaseUrl: shown[0]?.app.api ?? '/',
            version: config.version,
            mounts: shown.map((p) => mountFor(p.app)),
            home: first.route,
            nav,
            theme: false,
            authPath,
            ...(config.fetchFn ? { fetchFn: config.fetchFn } : {}),
          }}
        />
      );
    }
  }
}

function Notice({
  title,
  message,
  children,
}: {
  title: string;
  message: string;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-h-svh flex-col items-center justify-center gap-3 p-8 text-center">
      <h1 className="text-lg font-semibold">{title}</h1>
      <p className="text-sm text-muted-foreground">{message}</p>
      {children}
    </div>
  );
}
