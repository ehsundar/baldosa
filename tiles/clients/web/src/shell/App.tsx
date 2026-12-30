/**
 * Baldosa's view: the full-viewport wall (a WebGL2 canvas the controller draws on), the BUI screen
 * stack over it (`Panel`), the dock (Wall, My tiles, Wallet, Profile; signed in only), toasts and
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
import { BLEED_PX, useWallUnderBars } from './under-bars';

export function App() {
  const { confirm, dialog } = useConfirm();
  // `confirm` is stable, so the controller is made once.
  const controller = useMemo(() => new ShellController({ confirm, toast: showToast }), [confirm]);
  const snap = useSyncExternalStore(controller.subscribe, controller.getSnapshot);
  const canvas = useRef<HTMLCanvasElement | null>(null);
  const underBars = useWallUnderBars();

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
    // No box around it all: the wall may belong to the page while everything over it stays put.
    <>
      <canvas
        ref={canvas}
        aria-label="Baldosa wall"
        tabIndex={0}
        className={cn(
          'block w-full cursor-grab touch-none bg-[var(--wall)] outline-none active:cursor-grabbing',
          underBars ? 'absolute top-0 left-0' : 'fixed inset-0 h-full',
        )}
        style={underBars ? { height: `calc(100dvh + ${2 * BLEED_PX}px)` } : undefined}
      />
      <a
        href="/apps/"
        aria-label="Baldosa, all apps"
        className="fixed top-[calc(1rem+env(safe-area-inset-top))] left-4 rounded-lg focus-ring"
      >
        <BrandMark className="size-9" />
      </a>
      {snap.error !== null && (
        <div className="pointer-events-none fixed inset-0 grid place-items-center p-8" role="alert">
          <Card className="pointer-events-auto max-w-sm text-center">
            <CardContent className="flex flex-col items-center gap-4">
              <p className="text-body">{snap.error}</p>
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
      <Toaster />
    </>
  );
}

function Dock({ snap, controller }: { snap: ShellSnapshot; controller: ShellController }) {
  const user = snap.user;
  // Visitors see the wall and nothing else: they sign in when they want a tile (or on the apps page).
  if (!snap.ready || !user) return null;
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
      className="flex min-w-15 flex-col items-center justify-center gap-1 rounded-button px-2 py-1.5 text-xs font-semibold whitespace-nowrap text-muted-foreground focus-ring-inset transition-colors hover:text-foreground aria-[current=page]:bg-accent aria-[current=page]:text-foreground [@media(pointer:coarse)]:min-h-13"
      onClick={() => {
        controller.openTab(route);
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
        'fixed bottom-[calc(1rem+env(safe-area-inset-bottom))] z-10 -translate-x-1/2 transition-all duration-300',
        snap.sidePanelOpen ? 'left-[calc((100%-min(26.25rem,100%))/2)]' : 'left-1/2',
        snap.sheetOpen && 'pointer-events-none translate-y-[150%] opacity-0',
      )}
    >
      <div className="flex items-center gap-1 rounded-card border bg-sidebar/95 p-1.5 shadow-lg backdrop-blur">
        {tab('wall', 'Wall', <BuiIcon icon="grid" className="size-5" />, null)}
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
                  className="absolute -top-1.5 -right-2 grid h-4 min-w-4 place-items-center rounded-full bg-brand px-1 text-[0.625rem] leading-none font-semibold text-primary-foreground"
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
            className="grid size-5 place-items-center rounded-[28%] bg-brand text-[0.6rem] font-semibold text-primary-foreground"
          >
            {initials(user.display_name)}
          </span>,
          PROFILE_ROUTE,
          `Your profile (${user.display_name})`,
        )}
      </div>
    </nav>
  );
}
