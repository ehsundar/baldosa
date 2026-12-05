/**
 * The app shell every BUI app shares: routes are URLs under the app's base path, screens come from the
 * app's API, and the shell provides the chrome (nav, account menu), the screen stack (pages, sheets,
 * full-screen dialogs), toasts, confirmations and platform sign-in (docs/16-identity.md §4).
 *
 * An app is `createApp(config)` plus whatever islands and app actions it adds.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { toast as sonner } from 'sonner';
import { ArrowLeft, LogIn, LogOut, X } from 'lucide-react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '../components/ui/alert-dialog';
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
import { Skeleton } from '../components/ui/skeleton';
import { Toaster } from '../components/ui/sonner';
import { cn } from '../lib/utils';
import { ApiClient, DocumentError, HttpError, isRoute } from '../protocol/api';
import {
  DEFAULT_THEME,
  GENERIC_ERROR,
  enumOr,
  TONES,
  type Action,
  type Confirm,
  type Screen,
  type Theme,
} from '../protocol/types';
import { BuiEnvProvider, type IslandRegistry } from '../render/context';
import type { BuiHost } from '../render/host';
import { BuiIcon } from '../render/icons';
import { BuiScreen } from '../render/screen';
import { TOAST_KIND } from '../render/styles';
import { BuiAvatar } from '../render/values';
import { normaliseBase, stripBase, withBase } from './base-path';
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

export interface NavItem {
  readonly label: string;
  readonly route: string;
  /** A BUI icon name (`docs/12-server-driven-ui.md` §4.2). */
  readonly icon?: string;
}

export interface AppConfig {
  /** The app's id at the identity service (`[apps.<id>]`), e.g. `finexito`. */
  readonly appId: string;
  /** Shown in the chrome and the document title. */
  readonly name: string;
  /** The app's path on the origin, normally `import.meta.env.BASE_URL` (`/finexito/`). */
  readonly basePath: string;
  /** The app's API through the gateway, e.g. `/finexito/api`. */
  readonly apiBaseUrl: string;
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

/** The route for the address bar: path inside the app plus query; anything unroutable is `/`. */
function routeOf(loc: Pick<Location, 'pathname' | 'search'>, base: string): string {
  const route = stripBase(loc.pathname, base) + loc.search;
  return isRoute(route) ? route : '/';
}

/** Mounts the app into `element` (default `#app`). */
export function createApp(config: AppConfig, element?: HTMLElement | null): void {
  const el = element ?? document.getElementById('app');
  if (!el) throw new Error('createApp: no element to mount into (#app).');
  createRoot(el).render(<BuiApp config={config} />);
}

interface ConfirmRequest {
  readonly confirm: Confirm;
  readonly resolve: (ok: boolean) => void;
}

export function BuiApp({ config }: { config: AppConfig }) {
  const base = normaliseBase(config.basePath);
  const authPath = config.authPath ?? '/auth';
  const fetchFn = config.fetchFn ?? globalThis.fetch.bind(globalThis);
  const islandNames = useMemo(() => Object.keys(config.islands ?? {}).sort(), [config.islands]);
  const api = useMemo(
    () =>
      new ApiClient({
        apiBaseUrl: config.apiBaseUrl.replace(/\/+$/, ''),
        clientId: `web/${config.version}`,
        islands: islandNames,
        fetchFn,
      }),
    [config.apiBaseUrl, config.version, islandNames, fetchFn],
  );

  // The stack lives in state for rendering and in a ref for callbacks; `commit` keeps them equal.
  const [stack, setStack] = useState<Entry[]>(() => [entry(routeOf(location, base), 0, 'page')]);
  const stackRef = useRef(stack);
  const commit = useCallback((next: Entry[]) => {
    stackRef.current = next;
    setStack(next);
  }, []);
  const [theme, setTheme] = useState<Theme>(DEFAULT_THEME);
  const [user, setUser] = useState<User | null | undefined>(undefined);
  const [navigating, setNavigating] = useState(false);
  const [confirming, setConfirming] = useState<ConfirmRequest | null>(null);

  /** Fetches `route` into the entry with `key` (revalidating with its ETag when it has one). */
  const load = useCallback(
    async (key: number, route: string, etag: string | null) => {
      try {
        const res = await api.screen(route, etag);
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
    [api, commit],
  );

  /** Starts again from the route in the address bar (Back past the first entry, a foreign history entry). */
  const resetToLocation = useCallback(() => {
    const first = entry(routeOf(location, base), 0, 'page');
    commit([first]);
    history.replaceState({ bui: 1 }, '', location.href);
    void load(first.key, first.route, null);
  }, [base, commit, load]);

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
      credentials: 'include',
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

  // Brand tokens from the theme.
  useEffect(() => {
    if (theme === DEFAULT_THEME) return undefined;
    const style = document.createElement('style');
    style.dataset.bui = 'theme';
    style.textContent =
      `:root{--brand:${theme.accent};--radius:${theme.corner_radius_dp}px}` +
      `@media (prefers-color-scheme: dark){:root:not(.light){--brand:${theme.accent_dark}}}`;
    document.head.append(style);
    return () => {
      style.remove();
    };
  }, [theme]);

  // The document title follows the top screen.
  const top = stack.at(-1);
  useEffect(() => {
    const title = top?.screen?.title;
    document.title = title ? `${title} — ${config.name}` : config.name;
  }, [top?.screen?.title, config.name]);

  const signIn = useCallback(
    (then: Action | null) => {
      const route =
        then?.type === 'navigate' && isRoute(then.route) ? then.route : routeOf(location, base);
      const returnTo = withBase(route, base);
      location.assign(
        `${authPath}/login?app=${encodeURIComponent(config.appId)}&return_to=${encodeURIComponent(returnTo)}`,
      );
    },
    [authPath, base, config.appId],
  );

  const host = useMemo<BuiHost>(
    () => ({
      async navigate(route, presentation) {
        setNavigating(true);
        try {
          const res = await api.screen(route);
          if (res.kind !== 'screen') return;
          const placement: Placement = presentation ?? res.screen.presentation;
          const s = place(stackRef.current, route, res.screen, res.etag, placement);
          commit(s);
          const url = withBase(route, base);
          if (placement === 'replace') history.replaceState({ bui: s.length }, '', url);
          else history.pushState({ bui: s.length }, '', url);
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
        const res = await api.screen(route);
        if (res.kind !== 'screen') throw new DocumentError('Unexpected 304.');
        return res.screen;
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
        refetch(dependents(stackRef.current, new Set(keys)));
      },
      toast(t) {
        const kind = TOAST_KIND[enumOr(t.tone, TONES, 'neutral')];
        sonner[kind](t.text);
      },
      confirm(confirm) {
        return new Promise<boolean>((resolve) => {
          setConfirming({ confirm, resolve });
        });
      },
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
        await fetchFn(`${authPath}/logout`, {
          method: 'POST',
          credentials: 'include',
          headers: { Accept: 'application/json' },
        }).catch(() => undefined);
        location.assign(withBase('/', base));
      },
      appAction(action) {
        return config.appAction?.(action) ?? false;
      },
    }),
    [api, base, authPath, commit, config, fetchFn, refetch, signIn],
  );

  const env = useMemo(
    () => ({ host, theme, islands: config.islands ?? {} }),
    [host, theme, config.islands],
  );
  const layers = visible(stack);
  const page = layers[0];
  const overlays = layers.slice(1);
  // The nav follows the first page of the stack: the one the nav (or a deep link) opened.
  const pageRoute = stack[0]?.route ?? '/';

  const back = (e: Entry): ReactNode =>
    canGoBack(stack, e) ? (
      <Button
        variant="ghost"
        size="icon"
        aria-label="Back"
        onClick={() => {
          history.back();
        }}
      >
        <ArrowLeft />
      </Button>
    ) : null;

  return (
    <BuiEnvProvider env={env}>
      <div className="flex min-h-svh bg-background">
        {navigating && (
          <div
            className="fixed inset-x-0 top-0 z-[60] h-0.5 animate-pulse bg-brand"
            role="progressbar"
            aria-label="Loading"
          />
        )}
        <Sidebar config={config} route={pageRoute} user={user} host={host} />
        <div className="flex min-w-0 flex-1 flex-col">
          <MobileTopBar config={config} user={user} host={host} />
          <main className="mx-auto flex w-full max-w-2xl flex-1 flex-col px-4 pt-4 pb-24 md:px-8 md:pt-8 md:pb-8">
            {page && (
              <EntryView
                entry={page}
                leading={back(page)}
                host={host}
                onRetry={() => void load(page.key, page.route, null)}
              />
            )}
          </main>
          <BottomNav config={config} route={pageRoute} host={host} />
        </div>
      </div>
      {overlays.map((o) => (
        <Overlay
          key={`${o.layer}`}
          entry={o}
          onClose={() => {
            closeLayer(stackRef.current, o.layer);
          }}
        >
          <EntryView
            entry={o}
            leading={back(o)}
            host={host}
            onRetry={() => void load(o.key, o.route, null)}
            trailing={
              <Button
                variant="ghost"
                size="icon"
                aria-label="Close"
                onClick={() => {
                  closeLayer(stackRef.current, o.layer);
                }}
              >
                <X />
              </Button>
            }
          />
        </Overlay>
      ))}
      <AlertDialog
        open={confirming !== null}
        onOpenChange={(open) => {
          if (!open && confirming) {
            confirming.resolve(false);
            setConfirming(null);
          }
        }}
      >
        {confirming && (
          <AlertDialogContent>
            <AlertDialogHeader>
              <AlertDialogTitle>{confirming.confirm.title}</AlertDialogTitle>
              {confirming.confirm.message && (
                <AlertDialogDescription className="break-words">
                  {confirming.confirm.message}
                </AlertDialogDescription>
              )}
            </AlertDialogHeader>
            <AlertDialogFooter>
              <AlertDialogCancel>{confirming.confirm.cancel_label}</AlertDialogCancel>
              <AlertDialogAction
                className={cn(
                  confirming.confirm.destructive &&
                    'bg-destructive text-white hover:bg-destructive/90',
                )}
                onClick={() => {
                  confirming.resolve(true);
                  setConfirming(null);
                }}
              >
                {confirming.confirm.confirm_label}
              </AlertDialogAction>
            </AlertDialogFooter>
          </AlertDialogContent>
        )}
      </AlertDialog>
      <Toaster position="bottom-center" />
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
    <div className="flex min-h-12 items-center gap-1 pb-2">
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
            <LogIn />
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
          <Button variant="outline" onClick={onRetry}>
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
        <h1 className="text-lg font-semibold">{title}</h1>
        <p className="text-sm text-muted-foreground">{message}</p>
        {children}
      </div>
    </div>
  );
}

function Overlay({
  entry: e,
  onClose,
  children,
}: {
  entry: Entry;
  onClose: () => void;
  children: ReactNode;
}) {
  const title = e.screen?.title ?? '';
  if (e.kind === 'full_screen') {
    return (
      <Dialog
        open
        onOpenChange={(open) => {
          if (!open) onClose();
        }}
      >
        <DialogContent
          showCloseButton={false}
          className="flex h-svh max-h-svh w-screen max-w-none flex-col overflow-y-auto rounded-none p-4 sm:max-w-none md:p-8"
        >
          <DialogTitle className="sr-only">{title}</DialogTitle>
          <div className="mx-auto flex w-full max-w-2xl flex-1 flex-col">{children}</div>
        </DialogContent>
      </Dialog>
    );
  }
  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <SheetContent
        side={window.matchMedia('(min-width: 900px)').matches ? 'right' : 'bottom'}
        showCloseButton={false}
        className="flex max-h-[90svh] flex-col overflow-y-auto p-4 data-[side=right]:max-h-none sm:max-w-md data-[side=right]:sm:max-w-md"
      >
        <SheetTitle className="sr-only">{title}</SheetTitle>
        {children}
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
    if (matches(item, path) && (best === null || item.route.length > best.route.length))
      best = item;
  }
  return best?.route ?? null;
}

function isActive(item: NavItem, route: string, nav: readonly NavItem[]): boolean {
  return activeNavRoute(nav, route) === item.route;
}

function Sidebar({
  config,
  route,
  user,
  host,
}: {
  config: AppConfig;
  route: string;
  user: User | null | undefined;
  host: BuiHost;
}) {
  const nav = config.nav ?? [];
  return (
    <aside className="sticky top-0 hidden h-svh w-60 shrink-0 flex-col border-r bg-sidebar text-sidebar-foreground md:flex">
      <div className="px-4 py-5 text-base font-semibold tracking-tight">{config.name}</div>
      <nav className="flex flex-1 flex-col gap-0.5 px-2" aria-label="Main">
        {nav.map((item) => (
          <NavLink
            key={item.route}
            item={item}
            base={normaliseBase(config.basePath)}
            active={isActive(item, route, nav)}
            host={host}
          />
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
  return (
    <a
      href={withBase(item.route, base)}
      aria-current={active ? 'page' : undefined}
      onClick={(e) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.button !== 0) return;
        e.preventDefault();
        void host.navigate(item.route, 'root');
      }}
      className={cn(
        compact
          ? 'flex flex-1 flex-col items-center gap-1 py-2 text-xs text-muted-foreground aria-[current=page]:text-foreground'
          : 'flex items-center gap-2 rounded-md px-3 py-2 text-sm hover:bg-sidebar-accent aria-[current=page]:bg-sidebar-accent aria-[current=page]:font-medium',
      )}
    >
      {item.icon && <BuiIcon icon={item.icon} className="size-4" />}
      {item.label}
    </a>
  );
}

function MobileTopBar({
  config,
  user,
  host,
}: {
  config: AppConfig;
  user: User | null | undefined;
  host: BuiHost;
}) {
  return (
    <div className="flex items-center justify-between border-b px-4 py-2 md:hidden">
      <span className="font-semibold tracking-tight">{config.name}</span>
      <AccountMenu user={user} host={host} />
    </div>
  );
}

function BottomNav({ config, route, host }: { config: AppConfig; route: string; host: BuiHost }) {
  const nav = config.nav ?? [];
  if (nav.length === 0) return null;
  return (
    <nav
      aria-label="Main"
      className="fixed inset-x-0 bottom-0 z-40 flex border-t bg-background/95 pb-[env(safe-area-inset-bottom)] backdrop-blur md:hidden"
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
  if (user === undefined)
    return <Skeleton className={wide ? 'h-10 w-full' : 'size-8 rounded-full'} />;
  if (user === null) {
    return (
      <Button
        variant={wide ? 'ghost' : 'outline'}
        size="sm"
        className={cn(wide && 'w-full justify-start')}
        onClick={() => {
          host.signIn(null);
        }}
      >
        <LogIn />
        Sign in
      </Button>
    );
  }
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          className={cn(
            wide ? 'h-auto w-full justify-start px-2 py-1.5' : 'size-8 rounded-full p-0',
          )}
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
          <LogOut />
          Sign out
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
