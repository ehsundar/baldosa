/**
 * Baldosa's view: the full-viewport wall (a WebGL2 canvas the controller draws on), the BUI screen
 * stack over it (`Panel`), the dock (Wall, My tiles, Wallet, Profile — or Sign in), toasts and
 * confirmations. All behaviour is in `ShellController`; this only draws its snapshot.
 */
import { useEffect, useMemo, useRef, useSyncExternalStore } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import {
  BrandMark,
  BuiEnvProvider,
  Toaster,
  initials,
  unreadLabel,
  showToast,
  useConfirm,
  useThemeStyle,
  type BuiEnv,
} from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { Card, CardContent } from '@ehsandar/bui/components/ui/card';
import { cn } from '@ehsandar/bui/lib/utils';
import {
  INBOX_ROUTE,
  MY_TILES_ROUTE,
  PROFILE_ROUTE,
  ShellController,
  WALLET_ROUTE,
  type ShellSnapshot,
  type TabId,
} from './controller';
import { Panel } from './Panel';

export function App() {
  const { confirm, dialog } = useConfirm();
  // `confirm` is stable, so the controller is made once.
  const controller = useMemo(() => new ShellController({ confirm, toast: showToast }), [confirm]);
  const snap = useSyncExternalStore(controller.subscribe, controller.getSnapshot);
  const canvas = useRef<HTMLCanvasElement | null>(null);

  useEffect(() => {
    if (canvas.current) void controller.boot(canvas.current);
    return () => {
      controller.teardown();
    };
  }, [controller]);

  useThemeStyle(snap.theme);
  const nav = controller.navigator;
  const env = useMemo<BuiEnv | null>(
    () => (nav ? { host: nav, theme: snap.theme, islands: snap.islands } : null),
    [nav, snap.theme, snap.islands],
  );

  return (
    <div className="fixed inset-0 overflow-hidden bg-[var(--wall)]">
      <canvas
        ref={canvas}
        aria-label="Baldosa wall"
        tabIndex={0}
        className="block size-full cursor-grab touch-none outline-none active:cursor-grabbing"
      />
      <a
        href="/"
        aria-label="Baldosa, all apps"
        className="absolute top-[calc(1rem+env(safe-area-inset-top))] left-4 rounded-lg shadow-md outline-offset-2"
      >
        <BrandMark className="size-9" />
      </a>
      {snap.error !== null && (
        <div
          className="pointer-events-none absolute inset-0 grid place-items-center p-8"
          role="alert"
        >
          <Card className="pointer-events-auto max-w-sm text-center">
            <CardContent className="flex flex-col items-center gap-4">
              <p className="text-sm">{snap.error}</p>
              {snap.canRetry && (
                <Button
                  onClick={() => {
                    controller.retry();
                  }}
                >
                  Try again
                </Button>
              )}
            </CardContent>
          </Card>
        </div>
      )}
      {env && nav && (
        <BuiEnvProvider env={env}>
          <Dock snap={snap} controller={controller} />
          <Panel
            entries={snap.entries}
            busy={snap.busy}
            wide={snap.wide}
            onBack={() => {
              nav.dismiss();
            }}
            onClose={() => {
              nav.closeAll();
            }}
            onRetry={(entry) => void nav.reload(entry)}
          />
        </BuiEnvProvider>
      )}
      {dialog}
      <Toaster position="bottom-center" />
    </div>
  );
}

function Dock({ snap, controller }: { snap: ShellSnapshot; controller: ShellController }) {
  if (!snap.ready || !snap.authKnown) return null;
  const user = snap.user;
  const tab = (
    id: TabId,
    label: string,
    icon: React.ReactNode,
    route: string | null,
    aria?: string,
  ) => (
    <button
      key={id}
      type="button"
      aria-current={snap.activeTab === id ? 'page' : undefined}
      aria-label={aria}
      title={aria ?? label}
      className="flex min-w-16 flex-col items-center gap-1 rounded-lg px-3 py-1.5 text-xs text-muted-foreground transition-colors hover:text-foreground aria-[current=page]:text-foreground [@media(pointer:coarse)]:min-h-11"
      onClick={() => {
        if (id === 'sign_in') controller.navigator?.signIn(null);
        else controller.openTab(route);
      }}
    >
      {icon}
      <span>{label}</span>
    </button>
  );
  return (
    <nav
      aria-label="Main"
      inert={snap.sheetOpen}
      className={cn(
        'absolute bottom-[calc(1rem+env(safe-area-inset-bottom))] z-10 -translate-x-1/2 transition-all duration-300',
        snap.sidePanelOpen ? 'left-[calc((100%-min(28rem,100%))/2)]' : 'left-1/2',
        snap.sheetOpen && 'pointer-events-none translate-y-[150%] opacity-0',
      )}
    >
      <div className="flex items-center gap-1 rounded-2xl border bg-background/90 p-1 shadow-lg backdrop-blur">
        {tab('wall', 'Wall', <BuiIcon icon="grid" className="size-5" />, null)}
        {user ? (
          <>
            {tab('tiles', 'My tiles', <BuiIcon icon="image" className="size-5" />, MY_TILES_ROUTE)}
            {tab('wallet', 'Wallet', <BuiIcon icon="wallet" className="size-5" />, WALLET_ROUTE)}
            {snap.unread !== null &&
              tab(
                'inbox',
                'Inbox',
                <span className="relative">
                  <BuiIcon icon="bell" className="size-5" />
                  {snap.unread > 0 && (
                    <span
                      aria-hidden="true"
                      className="absolute -top-1.5 -right-2 grid h-4 min-w-4 place-items-center rounded-full bg-brand px-1 text-[0.625rem] leading-none font-semibold text-white"
                    >
                      {unreadLabel(snap.unread)}
                    </span>
                  )}
                </span>,
                INBOX_ROUTE,
                snap.unread > 0 ? `Inbox, ${snap.unread} unread` : undefined,
              )}
            {tab(
              'profile',
              'Profile',
              <span
                aria-hidden="true"
                className="grid size-5 place-items-center rounded-full bg-brand text-[0.6rem] font-semibold text-white"
              >
                {initials(user.display_name)}
              </span>,
              PROFILE_ROUTE,
              `Your profile (${user.display_name})`,
            )}
          </>
        ) : (
          tab('sign_in', 'Sign in', <BuiIcon icon="sign_in" className="size-5" />, null)
        )}
      </div>
    </nav>
  );
}
