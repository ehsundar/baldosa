/**
 * The app shell every BUI app shares: routes are URLs under the app's base path, screens come from the
 * app's API, and the shell provides the chrome (nav, account menu), the screen stack (pages, sheets,
 * full-screen dialogs), toasts, confirmations and platform sign-in (identity/docs/identity.md §4).
 *
 * An app is `createApp(config)` plus whatever islands and app actions it adds. A shell can also draw
 * other apps' screens under its own routes (`mounts`, the admin site: ADR-0024).
 */
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { toast as sonner } from 'sonner';
import { Button } from '../components/ui/button';
import { Dialog, DialogContent, DialogTitle } from '../components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '../components/ui/dropdown-menu';
import { Sheet, SheetContent, SheetTitle } from '../components/ui/sheet';
import { useClosing } from '../hooks/use-closing';
import { LoadingOver } from '../components/ui/loading';
import { Skeleton } from '../components/ui/skeleton';
import { Toaster } from '../components/ui/sonner';
import { cn } from '../lib/utils';
import { ApiClient, DocumentError, HttpError, isRoute } from '../protocol/api';
import { endSession, webFetch } from '../protocol/session';
import {
  DEFAULT_THEME,
  GENERIC_ERROR,
  type Action,
  type Screen,
  type Theme,
} from '../protocol/types';
import { AudioIsland } from '../render/audio';
import { EditorIsland } from '../render/editor';
import { BuiEnvProvider, type BuiEnv, type IslandRegistry } from '../render/context';
import type { BuiHost } from '../render/host';
import { BuiIcon } from '../render/icons';
import { BuiScreen } from '../render/screen';
import { BuiAvatar } from '../render/values';
import { AppMark } from './brand';
import { useConfirm } from './confirm';
import { useThemeStyle } from './theme';
import { showToast } from './toast';
import { normaliseBase, stripBase, withBase } from './base-path';
import { elsewhere, elsewhereInApp, inApp, inward, mountOf, outward, type Mount } from './mounts';
import { unreadLabel, useUnread, type InboxOptions, type Unread } from './inbox';
import {
  canGoBack,
  dependents,
  entry,
  place,
  update,
  visible,
  type Entry,
  type Placement,
} from './stack';

/** The page with every app (`landing/apps/`). */
const APPS_PATH = '/apps/';

export interface NavItem {
  readonly label: string;
  readonly route: string;
  /** A BUI icon name (`bui/docs/server-driven-ui.md` §4.2). */
  readonly icon?: string;
  /** An action rather than a place (e.g. "New task"): opens the route as the server presents it (a
   * sheet over the current page), is never highlighted, and stands out in the bottom bar. */
  readonly opens?: 'sheet';
  /** A heading the item is listed under (the admin site: the app it belongs to). Grouped navigation
   * is a menu on narrow screens instead of a bottom bar. */
  readonly group?: string;
  /** A short note beside the label (`Offline`). */
  readonly note?: string;
}

export interface AppConfig {
  /** The app's id at the identity service (`[apps.<id>]`), e.g. `todos`. */
  readonly appId: string;
  /** Shown in the chrome and the document title. */
  readonly name: string;
  /** Its icon, a path on the origin. Default: the platform's symbol. */
  readonly icon?: string;
  /** The app's path on the origin, normally `import.meta.env.BASE_URL` (`/todos/`). */
  readonly basePath: string;
  /** The app's API through the gateway, e.g. `/todos/api` (routes outside every mount). */
  readonly apiBaseUrl: string;
  /** Other apps' screens under this shell's routes (`shell/mounts.ts`). */
  readonly mounts?: readonly Mount[];
  /** The route the shell shows for `/` (default `/` itself). */
  readonly home?: string;
  /** The app's version, sent as `Baldosa-Client: web/<version>`. */
  readonly version: string;
  /** Main navigation (sidebar on wide screens, bottom bar on narrow ones). */
  readonly nav?: readonly NavItem[];
  /** The app's native islands by name. */
  readonly islands?: IslandRegistry;
  /** App-specific action types (e.g. Baldosa's `grid_focus`); return `false` to show the notice. */
  readonly appAction?: (action: Action) => boolean;
  /** Fetch `GET /v1/ui/theme` (brand accent, radius, coin words). Default `true`. */
  readonly theme?: boolean;
  /** A bell with the unread count of messaging's inbox, mounted in the app by the gateway
   * (`messaging_inbox`, messaging/docs/messaging.md §8). Hidden when signed out or when the app has no
   * inbox mount (the count answers `404`). */
  readonly inbox?: boolean | InboxOptions;
  /** Origin path of the platform identity service. Default `/auth`. */
  readonly authPath?: string;
  readonly fetchFn?: typeof fetch;
}

interface User {
  readonly id: string;
  readonly email: string;
  readonly name: string;
  readonly picture: string | null;
}

/** The route for the address bar: path inside the app plus query; anything unroutable is `/`, and `/`
 * is `home` when there is one. */
function routeOf(loc: Pick<Location, 'pathname' | 'search'>, base: string, home?: string): string {
  const route = stripBase(loc.pathname, base) + loc.search;
  if (!isRoute(route)) return home ?? '/';
  return route === '/' && home ? home : route;
}

/** Mounts the app into `element` (default `#app`). */
export function createApp(config: AppConfig, element?: HTMLElement | null): void {
  const el = element ?? document.getElementById('app');
  if (!el) throw new Error('createApp: no element to mount into (#app).');
  createRoot(el).render(<BuiApp config={config} />);
}

export function BuiApp({ config }: { config: AppConfig }) {
  const base = normaliseBase(config.basePath);
  const authPath = config.authPath ?? '/auth';
  const fetchFn = config.fetchFn ?? webFetch;
  const islands = useMemo<IslandRegistry>(
    () => ({ audio: AudioIsland, editor: EditorIsland, ...config.islands }),
    [config.islands],
  );
  const islandNames = useMemo(() => Object.keys(islands).sort(), [islands]);
  const mounts = useMemo(() => config.mounts ?? [], [config.mounts]);
  const home = config.home;
  const clientFor = useMemo(() => {
    const make = (apiBaseUrl: string) =>
      new ApiClient({
        apiBaseUrl: apiBaseUrl.replace(/\/+$/, ''),
        clientId: `web/${config.version}`,
        islands: islandNames,
        fetchFn,
      });
    const own = make(config.apiBaseUrl);
    const byMount = new Map(mounts.map((m) => [m.id, make(m.apiBaseUrl)]));
    return (mount: Mount | null) => (mount ? byMount.get(mount.id) : undefined) ?? own;
  }, [config.apiBaseUrl, config.version, islandNames, fetchFn, mounts]);
  const api = useMemo(() => clientFor(null), [clientFor]);
  /** Fetches a shell route from the API it belongs to. */
  const fetchRoute = useCallback(
    (route: string, etag?: string | null) => {
      const mount = mountOf(mounts, route);
      return clientFor(mount).screen(mount ? inward(mount, route) : route, etag);
    },
    [clientFor, mounts],
  );

  // The stack lives in state for rendering and in a ref for callbacks; `commit` keeps them equal.
  const [stack, setStack] = useState<Entry[]>(() => [
    entry(routeOf(location, base, home), 0, 'page'),
  ]);
  const stackRef = useRef(stack);
  const commit = useCallback((next: Entry[]) => {
    stackRef.current = next;
    setStack(next);
  }, []);
  const [theme, setTheme] = useState<Theme>(DEFAULT_THEME);
  const [user, setUser] = useState<User | null | undefined>(undefined);
  const [navigating, setNavigating] = useState(false);
  const { confirm: askConfirm, dialog: confirmDialog } = useConfirm();
  const inboxRoute =
    config.inbox === true ? '/inbox' : config.inbox ? (config.inbox.route ?? '/inbox') : null;
  const { unread, refresh: refreshUnread } = useUnread({
    apiBaseUrl: config.apiBaseUrl,
    clientId: `web/${config.version}`,
    fetchFn,
    enabled: inboxRoute !== null && !!user,
  });
  const bell = inboxRoute !== null && user ? { route: inboxRoute, unread } : null;

  /** Fetches `route` into the entry with `key` (revalidating with its ETag when it has one). Only the
   * latest fetch of an entry counts: an older answer that arrives late is dropped. */
  const latestLoad = useRef(new Map<number, number>());
  const load = useCallback(
    async (key: number, route: string, etag: string | null) => {
      const turn = (latestLoad.current.get(key) ?? 0) + 1;
      latestLoad.current.set(key, turn);
      const late = () => latestLoad.current.get(key) !== turn;
      try {
        const res = await fetchRoute(route, etag);
        if (late()) return;
        if (res.kind === 'not_modified') return;
        commit(
          update(stackRef.current, key, (e) => ({
            ...e,
            screen: res.screen,
            etag: res.etag,
            status: 'ready',
          })),
        );
      } catch (err) {
        if (late()) return;
        const status =
          err instanceof HttpError && err.status === 401
            ? 'sign_in'
            : err instanceof HttpError && err.status === 404
              ? 'not_found'
              : 'error';
        commit(
          update(stackRef.current, key, (e) =>
            e.screen && status === 'error' ? e : { ...e, status },
          ),
        );
      }
    },
    [fetchRoute, commit],
  );

  /** Starts again from the route in the address bar (Back past the first entry, a foreign history entry). */
  const resetToLocation = useCallback(() => {
    const first = entry(routeOf(location, base, home), 0, 'page');
    commit([first]);
    history.replaceState({ bui: 1 }, '', location.href);
    void load(first.key, first.route, null);
  }, [base, home, commit, load]);

  const refetch = useCallback(
    (entries: readonly Entry[]) => {
      for (const e of entries) void load(e.key, e.route, e.etag);
    },
    [load],
  );

  // Start-up: the first screen, the theme and who is signed in.
  useEffect(() => {
    const first = stackRef.current[0];
    history.replaceState({ bui: 1 }, '', location.href);
    if (first) void load(first.key, first.route, null);
    if (config.theme !== false) {
      api.theme().then(setTheme, () => undefined);
    }
    fetchFn(`${authPath}/session`, {
      headers: { Accept: 'application/json' },
    })
      .then(async (res) => {
        if (!res.ok) {
          setUser(null);
          return;
        }
        const body = (await res.json()) as { user?: Partial<User> };
        const u = body.user;
        setUser(
          u && typeof u.id === 'string'
            ? {
                id: u.id,
                email: typeof u.email === 'string' ? u.email : '',
                name: typeof u.name === 'string' && u.name !== '' ? u.name : (u.email ?? ''),
                picture: typeof u.picture === 'string' ? u.picture : null,
              }
            : null,
        );
      })
      .catch(() => {
        setUser(null);
      });
    // Once, at start-up: later changes of these come with a new page load.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Back / Forward: pop to the depth recorded in the history entry, else start again from the URL.
  useEffect(() => {
    const onPop = (e: PopStateEvent) => {
      const depth = (e.state as { bui?: unknown } | null)?.bui;
      const s = stackRef.current;
      if (typeof depth === 'number' && depth >= 1 && depth < s.length) {
        const kept = s.slice(0, depth);
        commit(kept);
        const top = kept.at(-1);
        if (top?.screen?.refresh?.on_appear) refetch([top]);
      } else {
        resetToLocation();
      }
    };
    addEventListener('popstate', onPop);
    return () => {
      removeEventListener('popstate', onPop);
    };
  }, [commit, refetch, resetToLocation]);

  // Coming back to the tab refreshes what asks for it (`refresh.on_appear`, stale-while-revalidate).
  useEffect(() => {
    const onFocus = () => {
      if (document.visibilityState === 'hidden') return;
      refetch(visible(stackRef.current).filter((e) => e.screen?.refresh?.on_appear));
    };
    addEventListener('focus', onFocus);
    document.addEventListener('visibilitychange', onFocus);
    return () => {
      removeEventListener('focus', onFocus);
      document.removeEventListener('visibilitychange', onFocus);
    };
  }, [refetch]);

  useThemeStyle(theme);

  // The document title follows the top screen.
  const top = stack.at(-1);
  useEffect(() => {
    const title = top?.screen?.title;
    document.title = title ? `${title} — ${config.name}` : config.name;
  }, [top?.screen?.title, config.name]);

  const signIn = useCallback(
    (then: Action | null) => {
      const route =
        then?.type === 'navigate' && isRoute(then.route)
          ? then.route
          : routeOf(location, base, home);
      const returnTo = withBase(route, base);
      location.assign(
        `${authPath}/login?app=${encodeURIComponent(config.appId)}&return_to=${encodeURIComponent(returnTo)}`,
      );
    },
    [authPath, base, home, config.appId],
  );

  const host = useMemo<BuiHost>(
    () => ({
      async navigate(route, presentation) {
        setNavigating(true);
        try {
          const res = await fetchRoute(route);
          if (res.kind !== 'screen') return;
          const placement: Placement = presentation ?? res.screen.presentation;
          const s = place(stackRef.current, route, res.screen, res.etag, placement);
          commit(s);
          const url = withBase(route, base);
          if (placement === 'replace') history.replaceState({ bui: s.length }, '', url);
          else history.pushState({ bui: s.length }, '', url);
          refreshUnread();
        } catch (err) {
          if (err instanceof HttpError && err.status === 401) {
            signIn({ type: 'navigate', route });
            return;
          }
          const text =
            err instanceof HttpError && err.status === 404
              ? 'This page doesn’t exist.'
              : err instanceof HttpError || err instanceof DocumentError
                ? GENERIC_ERROR
                : 'Check your connection and try again.';
          sonner.error(text);
        } finally {
          setNavigating(false);
        }
      },
      dismiss() {
        if (stackRef.current.length > 1) history.back();
      },
      async fetchScreen(route) {
        const res = await fetchRoute(route);
        if (res.kind !== 'screen') throw new DocumentError('Unexpected 304.');
        return res.screen;
      },
      fetchFile(path) {
        return api.file(path);
      },
      uploadPicture(endpoint, file) {
        return api.uploadPicture(endpoint, file);
      },
      postAction(actionId, body, key) {
        return api.action(actionId, body, key);
      },
      replace(current: Screen, next: Screen) {
        const wasTop = stackRef.current.at(-1)?.screen === current;
        commit(
          stackRef.current.map((e) =>
            e.screen === current ? { ...e, screen: next, route: next.route, etag: null } : e,
          ),
        );
        if (wasTop && isRoute(next.route)) {
          history.replaceState(history.state, '', withBase(next.route, base));
        }
      },
      invalidate(keys) {
        refreshUnread();
        // Keys belong to the app that sent them: only its screens refresh.
        refetch(
          dependents(stackRef.current, new Set(keys)).filter((e) => !mountOf(mounts, e.route)),
        );
      },
      toast: showToast,
      confirm: askConfirm,
      openUrl(url) {
        window.open(url, '_blank', 'noopener,noreferrer');
      },
      async share(url, text) {
        if (typeof navigator.share === 'function') {
          try {
            await navigator.share({ url, ...(text ? { text } : {}) });
            return;
          } catch {
            return; // cancelled
          }
        }
        if (await copyText(url)) sonner.message('Link copied');
      },
      copy: copyText,
      signIn,
      async signOut() {
        await endSession(fetchFn, `${authPath}/logout`).catch(() => undefined);
        location.assign(withBase('/', base));
      },
      appAction(action) {
        return config.appAction?.(action) ?? false;
      },
    }),
    [
      api,
      fetchRoute,
      mounts,
      askConfirm,
      base,
      authPath,
      commit,
      config,
      fetchFn,
      refetch,
      signIn,
      refreshUnread,
    ],
  );

  /** The host a mounted app's screens get: its routes translated, its API, its invalidation keys. */
  const mountedHost = useCallback(
    (mount: Mount): BuiHost => {
      const shellRoute = (route: string) => {
        const other = elsewhere(mounts, mount, route);
        return other ? outward(other.mount, other.route) : outward(mount, route);
      };
      const mountApi = clientFor(mount);
      return {
        ...host,
        async navigate(route, presentation) {
          const r = shellRoute(route);
          if (r === null) host.openUrl(elsewhereInApp(mounts, route) ?? inApp(mount, route));
          else await host.navigate(r, presentation);
        },
        async fetchScreen(route) {
          const other = elsewhere(mounts, mount, route);
          const res = other
            ? await clientFor(other.mount).screen(other.route)
            : await mountApi.screen(route);
          if (res.kind !== 'screen') throw new DocumentError('Unexpected 304.');
          return res.screen;
        },
        fetchFile(path) {
          return mountApi.file(path);
        },
        uploadPicture(endpoint, file) {
          return mountApi.uploadPicture(endpoint, file);
        },
        postAction(actionId, body, key) {
          return mountApi.action(actionId, body, key);
        },
        replace(current, next) {
          const r =
            shellRoute(next.route) ?? stackRef.current.find((e) => e.screen === current)?.route;
          host.replace(current, r ? { ...next, route: r } : next);
        },
        invalidate(keys) {
          const set = new Set(keys);
          refetch(
            dependents(stackRef.current, set).filter((e) => mountOf(mounts, e.route) === mount),
          );
        },
        signIn(then) {
          const r = then?.type === 'navigate' ? shellRoute(then.route) : null;
          host.signIn(r ? { type: 'navigate', route: r } : null);
        },
      };
    },
    [host, clientFor, mounts, refetch],
  );

  const env = useMemo<BuiEnv>(() => ({ host, theme, islands }), [host, theme, islands]);
  const envs = useMemo(
    () => new Map(mounts.map((m) => [m.id, { ...env, host: mountedHost(m) }])),
    [env, mounts, mountedHost],
  );
  /** The environment an entry's screen is drawn in: its mount's, else the shell's own. */
  const envOf = (e: Entry): BuiEnv => {
    const m = mountOf(mounts, e.route);
    return (m ? envs.get(m.id) : undefined) ?? env;
  };
  const layers = visible(stack);
  const page = layers[0];
  const overlays = useClosing(layers.slice(1), (e) => e.layer);
  // The nav follows the first page of the stack: the one the nav (or a deep link) opened.
  const pageRoute = stack[0]?.route ?? '/';

  const back = (e: Entry): ReactNode =>
    canGoBack(stack, e) ? (
      <Button
        variant="secondary"
        size="icon"
        aria-label="Back"
        onClick={() => {
          history.back();
        }}
      >
        <BuiIcon icon="back" />
      </Button>
    ) : null;

  return (
    <BuiEnvProvider env={env}>
      <div className="flex min-h-svh bg-background" data-bui-shell="">
        {navigating && <LoadingOver data-bui-chrome="" className="fixed z-[60]" />}
        <Sidebar config={config} route={pageRoute} user={user} host={host} bell={bell} />
        <div className="flex min-w-0 flex-1 flex-col">
          <MobileTopBar config={config} route={pageRoute} user={user} host={host} bell={bell} />
          {/* The tab bar's height on phones: a screen's footer sticks above it (render/screen.tsx). */}
          <main className="mx-auto flex w-full max-w-2xl flex-1 flex-col px-4 pt-4 pb-24 [--bui-tab-bar:calc(3.25rem+env(safe-area-inset-bottom))] md:px-8 md:pt-8 md:pb-8 md:[--bui-tab-bar:0px]">
            {page && (
              <BuiEnvProvider env={envOf(page)}>
                <EntryView
                  entry={page}
                  leading={back(page)}
                  host={host}
                  onRetry={() => void load(page.key, page.route, null)}
                />
              </BuiEnvProvider>
            )}
          </main>
          <BottomNav config={config} route={pageRoute} host={host} />
        </div>
      </div>
      {overlays.map(({ item: o, open }) => (
        <Overlay
          key={`${o.layer}`}
          entry={o}
          open={open}
          onClose={() => {
            closeLayer(stackRef.current, o.layer);
          }}
        >
          <BuiEnvProvider env={envOf(o)}>
            <EntryView
              entry={o}
              leading={back(o)}
              host={host}
              onRetry={() => void load(o.key, o.route, null)}
              trailing={
                <Button
                  variant="secondary"
                  size="icon"
                  aria-label="Close"
                  onClick={() => {
                    closeLayer(stackRef.current, o.layer);
                  }}
                >
                  <BuiIcon icon="close" />
                </Button>
              }
            />
          </BuiEnvProvider>
        </Overlay>
      ))}
      {confirmDialog}
      <Toaster />
    </BuiEnvProvider>
  );
}

/** Closes a sheet or dialog: back through history to just below its layer. */
function closeLayer(stack: readonly Entry[], layer: number): void {
  const below = stack.filter((e) => e.layer < layer).length;
  const steps = stack.length - below;
  if (steps > 0 && below > 0) history.go(-steps);
}

async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

function EntryView({
  entry: e,
  leading,
  trailing,
  host,
  onRetry,
}: {
  entry: Entry;
  leading: ReactNode;
  trailing?: ReactNode;
  host: BuiHost;
  onRetry: () => void;
}) {
  if (e.screen)
    return <BuiScreen key={e.key} screen={e.screen} leading={leading} trailing={trailing} />;
  const head = (leading != null || trailing != null) && (
    <div className="flex min-h-12 items-center gap-3 pb-2">
      {leading}
      <div className="flex-1" />
      {trailing}
    </div>
  );
  switch (e.status) {
    case 'loading':
      return (
        <div className="flex flex-col gap-4" aria-busy="true">
          {head}
          <Skeleton className="h-7 w-1/2" />
          <Skeleton className="h-24 w-full" />
          <Skeleton className="h-24 w-full" />
        </div>
      );
    case 'sign_in':
      return (
        <Notice
          head={head}
          title="Sign in to continue"
          message="You need to be signed in to see this."
        >
          <Button
            onClick={() => {
              host.signIn(null);
            }}
          >
            <BuiIcon icon="sign_in" />
            Sign in
          </Button>
        </Notice>
      );
    case 'not_found':
      return <Notice head={head} title="Not found" message="This page doesn’t exist." />;
    default:
      return (
        <Notice
          head={head}
          title="Couldn’t load this"
          message="Check your connection and try again."
        >
          <Button variant="secondary" onClick={onRetry}>
            Try again
          </Button>
        </Notice>
      );
  }
}

function Notice({
  head,
  title,
  message,
  children,
}: {
  head: ReactNode;
  title: string;
  message: string;
  children?: ReactNode;
}) {
  return (
    <div className="flex flex-col gap-4">
      {head}
      <div className="flex flex-col items-center gap-3 py-16 text-center">
        <h1 className="text-title font-semibold">{title}</h1>
        <p className="text-body text-muted-foreground">{message}</p>
        {children}
      </div>
    </div>
  );
}

function Overlay({
  entry: e,
  open,
  onClose,
  children,
}: {
  entry: Entry;
  /** `false` while it leaves the screen. */
  open: boolean;
  onClose: () => void;
  children: ReactNode;
}) {
  const title = e.screen?.title ?? '';
  if (e.kind === 'full_screen') {
    return (
      <Dialog
        open={open}
        onOpenChange={(o) => {
          if (!o) onClose();
        }}
      >
        <DialogContent
          showCloseButton={false}
          className="flex h-svh max-h-svh w-screen max-w-none flex-col overflow-y-auto rounded-none p-4 ring-0 pt-[calc(1rem+env(safe-area-inset-top))] sm:max-w-none md:p-8 md:pt-[calc(2rem+env(safe-area-inset-top))]"
        >
          <DialogTitle className="sr-only">{title}</DialogTitle>
          <div className="mx-auto flex w-full max-w-2xl flex-1 flex-col">{children}</div>
        </DialogContent>
      </Dialog>
    );
  }
  const wide = window.matchMedia('(min-width: 900px)').matches;
  return (
    <Sheet
      open={open}
      onOpenChange={(o) => {
        if (!o) onClose();
      }}
    >
      <SheetContent
        side={wide ? 'right' : 'bottom'}
        showCloseButton={false}
        onPullClose={onClose}
        className={cn('gap-0 overflow-hidden', !wide && 'max-h-[90svh]', wide && 'w-full')}
      >
        <SheetTitle className="sr-only">{title}</SheetTitle>
        <div
          data-sheet-scroll={wide ? 'side' : 'bottom'}
          className="min-h-0 flex-1 overflow-y-auto px-4 pb-[calc(1rem+env(safe-area-inset-bottom))]"
        >
          {/* As tall as the content, so that the header sticks all the way down. */}
          <div className="flex min-h-full flex-col">{children}</div>
        </div>
      </SheetContent>
    </Sheet>
  );
}

function matches(item: NavItem, path: string): boolean {
  return item.route === '/'
    ? path === '/'
    : path === item.route || path.startsWith(`${item.route}/`);
}

/** The nav item for a route: the one with the longest route that matches it (`/todos/browse`
 * beats `/todos`). */
export function activeNavRoute(nav: readonly NavItem[], route: string): string | null {
  const path = route.split('?')[0] ?? route;
  let best: NavItem | null = null;
  for (const item of nav) {
    if (item.opens) continue;
    if (matches(item, path) && (best === null || item.route.length > best.route.length))
      best = item;
  }
  return best?.route ?? null;
}

function isActive(item: NavItem, route: string, nav: readonly NavItem[]): boolean {
  return activeNavRoute(nav, route) === item.route;
}

interface BellState {
  readonly route: string;
  readonly unread: Unread;
}

/** The inbox's bell: opens the inbox; the badge shows unread items. Hidden while there is no count
 * (not known yet, or no inbox in this app). */
function InboxBell({
  bell,
  route,
  host,
  base,
}: {
  bell: BellState | null;
  route: string;
  host: BuiHost;
  base: string;
}) {
  if (bell?.unread == null) return null;
  const n = bell.unread;
  const path = route.split('?')[0] ?? route;
  const here = path === bell.route || path.startsWith(`${bell.route}/`);
  return (
    <Button
      asChild
      variant="ghost"
      size="icon"
      className="relative"
      aria-label={n > 0 ? `Inbox, ${n} unread` : 'Inbox'}
    >
      <a
        href={withBase(bell.route, base)}
        aria-current={here ? 'page' : undefined}
        onClick={(e) => {
          if (e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
          e.preventDefault();
          void host.navigate(bell.route, 'root');
        }}
      >
        <BuiIcon icon="bell" />
        {n > 0 && (
          <span
            aria-hidden="true"
            className="absolute -top-0.5 -right-0.5 grid h-4 min-w-4 place-items-center rounded-full bg-brand px-1 text-[0.625rem] leading-none font-semibold text-primary-foreground"
          >
            {unreadLabel(n)}
          </span>
        )}
      </a>
    </Button>
  );
}

/** The app's mark and name lead to all apps, as the logo on Baldosa's wall does. In the installed app,
 * which has no browser around it, this is the way out of an app. */
function HomeLink({ config }: { config: AppConfig }) {
  return (
    <div className="flex min-w-0 flex-1">
      <a
        href={APPS_PATH}
        aria-label={`${config.name}, all apps`}
        className="-ml-2 flex min-w-0 items-center gap-2 rounded-md px-2 py-1 focus-ring hover:bg-accent pointer-coarse:min-h-11"
      >
        <BuiIcon icon="back" className="size-4 shrink-0 text-muted-foreground" />
        <AppMark icon={config.icon} />
        <span className="truncate font-semibold tracking-tight">{config.name}</span>
      </a>
    </div>
  );
}

function Sidebar({
  config,
  route,
  user,
  host,
  bell,
}: {
  config: AppConfig;
  route: string;
  user: User | null | undefined;
  host: BuiHost;
  bell: BellState | null;
}) {
  const nav = config.nav ?? [];
  return (
    <aside
      data-bui-chrome=""
      className="sticky top-0 hidden h-svh w-60 shrink-0 flex-col border-r bg-sidebar pt-[env(safe-area-inset-top)] text-sidebar-foreground md:flex"
    >
      <div className="flex items-center gap-2 py-3.5 pr-2 pl-4">
        <HomeLink config={config} />
        <InboxBell bell={bell} route={route} host={host} base={normaliseBase(config.basePath)} />
      </div>
      <nav className="flex flex-1 flex-col gap-0.5 overflow-y-auto px-2 pb-2" aria-label="Main">
        {nav.map((item, i) => (
          <div key={item.route} className="contents">
            {item.group && item.group !== nav[i - 1]?.group && (
              <div className="px-3 pt-4 pb-1 text-xs font-medium text-muted-foreground first:pt-0">
                {item.group}
              </div>
            )}
            <NavLink
              item={item}
              base={normaliseBase(config.basePath)}
              active={isActive(item, route, nav)}
              host={host}
            />
          </div>
        ))}
      </nav>
      <div className="border-t p-2">
        <AccountMenu user={user} host={host} wide />
      </div>
    </aside>
  );
}

function NavLink({
  item,
  base,
  active,
  host,
  compact = false,
}: {
  item: NavItem;
  base: string;
  active: boolean;
  host: BuiHost;
  compact?: boolean;
}) {
  const action = item.opens === 'sheet';
  return (
    <a
      href={withBase(item.route, base)}
      aria-current={active ? 'page' : undefined}
      onClick={(e) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
        e.preventDefault();
        void host.navigate(item.route, action ? null : 'root');
      }}
      className={cn(
        compact
          ? 'group flex flex-1 flex-col items-center gap-1 py-2 text-xs font-semibold text-muted-foreground focus-ring-inset aria-[current=page]:text-foreground'
          : 'flex min-h-11 items-center gap-2.5 rounded-field px-3 text-[0.9375rem] font-semibold text-muted-foreground focus-ring-inset hover:text-foreground aria-[current=page]:bg-sidebar-accent aria-[current=page]:text-foreground',
      )}
    >
      {item.icon &&
        (compact && action ? (
          <span className="-mt-1 flex size-9 items-center justify-center rounded-field bg-primary text-primary-foreground group-active:bg-primary-pressed">
            <BuiIcon icon={item.icon} className="size-5" />
          </span>
        ) : (
          <BuiIcon icon={item.icon} className="size-4" />
        ))}
      <span className={cn(compact && action && 'sr-only')}>{item.label}</span>
      {item.note && !compact && (
        <span className="ml-auto text-xs text-muted-foreground">{item.note}</span>
      )}
    </a>
  );
}

/** Navigation with groups (the admin site) is too long for a bottom bar: it is a menu instead. */
function grouped(nav: readonly NavItem[]): boolean {
  return nav.some((item) => item.group);
}

function MobileTopBar({
  config,
  route,
  user,
  host,
  bell,
}: {
  config: AppConfig;
  route: string;
  user: User | null | undefined;
  host: BuiHost;
  bell: BellState | null;
}) {
  const nav = config.nav ?? [];
  return (
    <div
      data-bui-chrome=""
      className="flex items-center justify-between gap-2 border-b px-4 pt-[calc(0.5rem+env(safe-area-inset-top))] pb-2 md:hidden"
    >
      {grouped(nav) && <NavMenu nav={nav} route={route} host={host} />}
      <HomeLink config={config} />
      <InboxBell bell={bell} route={route} host={host} base={normaliseBase(config.basePath)} />
      <AccountMenu user={user} host={host} />
    </div>
  );
}

function NavMenu({ nav, route, host }: { nav: readonly NavItem[]; route: string; host: BuiHost }) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="ghost" size="icon" aria-label="Menu">
          <BuiIcon icon="menu" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start" className="max-h-[80svh] w-64 overflow-y-auto">
        {nav.map((item, i) => (
          <div key={item.route} className="contents">
            {item.group && item.group !== nav[i - 1]?.group && (
              <>
                {i > 0 && <DropdownMenuSeparator />}
                <DropdownMenuLabel className="text-xs text-muted-foreground">
                  {item.group}
                </DropdownMenuLabel>
              </>
            )}
            <DropdownMenuItem
              aria-current={isActive(item, route, nav) ? 'page' : undefined}
              onSelect={() => void host.navigate(item.route, item.opens ? null : 'root')}
            >
              {item.icon && <BuiIcon icon={item.icon} className="size-4" />}
              {item.label}
              {item.note && (
                <span className="ml-auto text-xs text-muted-foreground">{item.note}</span>
              )}
            </DropdownMenuItem>
          </div>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function BottomNav({ config, route, host }: { config: AppConfig; route: string; host: BuiHost }) {
  const nav = config.nav ?? [];
  if (nav.length === 0 || grouped(nav)) return null;
  return (
    <nav
      aria-label="Main"
      data-bui-chrome=""
      className="fixed inset-x-0 bottom-0 z-40 flex border-t bg-sidebar/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden"
    >
      {nav.map((item) => (
        <NavLink
          key={item.route}
          item={item}
          base={normaliseBase(config.basePath)}
          active={isActive(item, route, nav)}
          host={host}
          compact
        />
      ))}
    </nav>
  );
}

function AccountMenu({
  user,
  host,
  wide = false,
}: {
  user: User | null | undefined;
  host: BuiHost;
  wide?: boolean;
}) {
  if (user === undefined) return <Skeleton className={wide ? 'h-11 w-full' : 'size-8'} />;
  if (user === null) {
    return (
      <Button
        variant={wide ? 'ghost' : 'secondary'}
        size="sm"
        className={cn(wide && 'w-full justify-start')}
        onClick={() => {
          host.signIn(null);
        }}
      >
        <BuiIcon icon="sign_in" />
        Sign in
      </Button>
    );
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          className={cn(wide ? 'h-auto w-full justify-start px-2 py-1.5' : 'size-11 p-0')}
          aria-label="Account"
        >
          <BuiAvatar name={user.name} url={user.picture} size="small" />
          {wide && <span className="min-w-0 truncate text-sm">{user.name}</span>}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">
        <DropdownMenuLabel className="flex flex-col">
          <span className="truncate">{user.name}</span>
          <span className="truncate text-xs font-normal text-muted-foreground">{user.email}</span>
        </DropdownMenuLabel>
        <DropdownMenuSeparator />
        <DropdownMenuItem onSelect={() => void host.signOut()}>
          <BuiIcon icon="sign_out" />
          Sign out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
