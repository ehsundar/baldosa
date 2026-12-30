/**
 * Baldosa's view: the full-viewport wall (a WebGL2 canvas the controller draws on), the BUI screen
 * stack over it (`Panel`), putting a picture up (`Hang`), the dock and the coins (signed in only), the
 * way in for visitors, toasts and confirmations. All behaviour is in `ShellController`; this only draws its snapshot.
 */
import { useEffect, useMemo, useRef, useSyncExternalStore } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import {
  BrandMark,
  BuiAvatar,
  BuiEnvProvider,
  Toaster,
  showToast,
  useConfirm,
  useThemeStyle,
  type BuiEnv,
} from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { cn } from '@ehsandar/bui/lib/utils';
import {
  INBOX_ROUTE,
  MY_TILES_ROUTE,
  PROFILE_ROUTE,
  ShellController,
  COINS_ROUTE,
  type ShellSnapshot,
  type TabId,
} from './controller';
import { DraftCard, Hang } from './hang/Hang';
import logo from './logo.svg';
import { Panel } from './Panel';
import { Welcome } from './Welcome';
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

  useDrop(controller);
  useThemeStyle(snap.theme);
  const nav = controller.navigator;
  const env = useMemo<BuiEnv | null>(
    () => (nav ? { host: nav, theme: snap.theme, islands: snap.islands } : null),
    [nav, snap.theme, snap.islands],
  );

  // Framing a picture on a phone takes the whole screen.
  const covered = snap.hang.step?.at === 'frame' && !snap.wide;

  return (
    // No box around it all: the wall may belong to the page while everything over it stays put.
    <>
      <canvas
        ref={canvas}
        inert={covered}
        aria-label="Baldosa wall"
        tabIndex={0}
        className={cn(
          'block w-full cursor-grab touch-none bg-[var(--wall)] outline-none active:cursor-grabbing',
          underBars ? 'absolute top-0 left-0' : 'fixed inset-0 h-full',
        )}
        style={underBars ? { height: `calc(100dvh + ${2 * BLEED_PX}px)` } : undefined}
      />
      {!snap.wide && (
        <a
          href="/apps/"
          inert={covered}
          aria-label="Baldosa, all apps"
          className="fixed top-[calc(1rem+env(safe-area-inset-top))] left-4 rounded-lg focus-ring"
        >
          <BrandMark className="size-9" />
        </a>
      )}
      {snap.error !== null && (
        <Notice
          title={snap.offline ? 'You’re offline' : 'The wall is not here yet'}
          text={snap.error}
          onRetry={
            snap.canRetry
              ? () => {
                  controller.retry();
                }
              : null
          }
        />
      )}
      {env && nav && (
        <BuiEnvProvider env={env}>
          {snap.wide ? (
            <Bar snap={snap} controller={controller} />
          ) : (
            <Dock snap={snap} controller={controller} />
          )}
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
            report={controller.reportCover}
            underBar={underTheBar(snap)}
            onPoint={(route) => {
              controller.pointAt(route);
            }}
          />
          {controller.hang && snap.config && (
            <Hang
              state={snap.hang}
              flow={controller.hang}
              config={snap.config}
              rules={controller.rules}
              signedIn={snap.user !== null}
              wide={snap.wide}
              report={controller.reportCover}
            />
          )}
          <WayIn snap={snap} controller={controller} />
        </BuiEnvProvider>
      )}
      {dialog}
      <Toaster />
    </>
  );
}

/** What stands at the bottom of the wall while nothing else is open: one thing at a time. */
function WayIn({ snap, controller }: { snap: ShellSnapshot; controller: ShellController }) {
  const { hang, welcome } = snap;
  const bare = snap.ready && snap.authKnown && snap.entries.length === 0 && hang.step === null;
  if (snap.ready && snap.offline && bare)
    return (
      <Notice
        title="You’re offline"
        text="This is the wall as you last saw it."
        onRetry={() => {
          controller.refresh();
        }}
      />
    );
  // A picture that is not up yet is one of "My tiles" too.
  const mine = snap.entries.length === 1 && snap.entries[0]?.route === MY_TILES_ROUTE;
  if ((bare || (mine && hang.step === null)) && hang.draft?.leftAt === null)
    return (
      <Bottom raised={snap.user !== null && !snap.wide}>
        <DraftCard
          draft={hang.draft}
          onCarryOn={() => {
            controller.carryOn();
          }}
          onThrowAway={() => void controller.throwAway()}
        />
      </Bottom>
    );
  return (
    <>
      <Welcome
        open={welcome && bare}
        wide={snap.wide}
        days={snap.config?.first_tile_free_days ?? 0}
        words={snap.welcomeWords}
        onClose={() => {
          controller.closeWelcome();
        }}
        onFind={() => {
          controller.startHanging();
        }}
        report={controller.reportCover}
      />
      {bare && !welcome && !snap.user && (
        <Bottom>
          <Button
            size="lg"
            className="pointer-events-auto mb-[calc(2.125rem+env(safe-area-inset-bottom))] w-auto px-7 shadow-lg"
            onClick={() => {
              controller.startHanging();
            }}
          >
            Find a free tile
          </Button>
        </Bottom>
      )}
    </>
  );
}

/** Centred at the bottom of the screen; `raised` leaves room for the dock. */
function Bottom({ raised = false, children }: { raised?: boolean; children: React.ReactNode }) {
  return (
    <div
      className={cn(
        'pointer-events-none fixed inset-x-0 z-10 flex justify-center *:pointer-events-auto',
        raised ? 'bottom-[calc(6.5rem+env(safe-area-inset-bottom))] px-4' : 'bottom-0',
      )}
    >
      {children}
    </div>
  );
}

function Notice({
  title,
  text,
  onRetry,
}: {
  title: string;
  text: string;
  onRetry: (() => void) | null;
}) {
  return (
    <div
      role="alert"
      className="fixed inset-x-0 bottom-0 z-30 mx-auto flex flex-col gap-4.5 rounded-t-sheet border-t bg-background p-5 pb-[calc(1.25rem+env(safe-area-inset-bottom))] shadow-lg min-[600px]:bottom-8 min-[600px]:max-w-120 min-[600px]:rounded-sheet min-[600px]:border min-[600px]:pb-5"
    >
      <div className="flex flex-col gap-2">
        <h1 className="font-display text-moment font-semibold text-balance">{title}</h1>
        <p className="text-body text-muted-foreground">{text}</p>
      </div>
      {onRetry && (
        <Button size="lg" variant="secondary" onClick={onRetry}>
          Try again
        </Button>
      )}
    </div>
  );
}

/** A small mark on a place that has something new. */
function Dot() {
  return (
    <span
      aria-hidden="true"
      className="absolute -top-0.5 -right-1 size-2.5 rounded-full border-2 border-sidebar bg-brand"
    />
  );
}

/** The coins button's words. */
function coinsLabel(coins: number | null): string {
  return coins === null ? 'Your coins' : `You have ${coins} ${coins === 1 ? 'coin' : 'coins'}`;
}

const unreadNews = (unread: ShellSnapshot['unread']): string =>
  unread ? `${unread} new ${unread === 1 ? 'message' : 'messages'}` : '';

/** Whether the panel leaves the bar in view: the bar's own places open under it. */
function underTheBar(snap: ShellSnapshot): boolean {
  const first = snap.entries[0]?.route.split('?')[0] ?? '';
  return snap.user !== null && snap.hang.step === null && BAR_ROUTES.includes(first);
}

const BAR_ROUTES: readonly string[] = [MY_TILES_ROUTE, COINS_ROUTE, PROFILE_ROUTE, INBOX_ROUTE];

const BOX = 'flex h-14 items-center rounded-button border bg-sidebar shadow-lg';

/** A wide window: where to go at the top left, coins and "You" at the top right, zoom and the gold button below. */
function Bar({ snap, controller }: { snap: ShellSnapshot; controller: ShellController }) {
  const { user } = snap;
  const covered = snap.sidePanelOpen && !underTheBar(snap);
  const place = (id: TabId, label: string, route: string | null, news: string) => (
    <button
      type="button"
      aria-current={snap.activeTab === id ? 'page' : undefined}
      aria-label={news ? `${label}, ${news}` : undefined}
      className="relative flex h-11 items-center rounded-tile px-4 text-body font-semibold text-muted-foreground focus-ring-inset transition-colors hover:text-foreground aria-[current=page]:bg-accent aria-[current=page]:text-foreground"
      onClick={() => {
        controller.openTab(route);
      }}
    >
      <span className="relative">
        {label}
        {news && <Dot />}
      </span>
    </button>
  );
  const coins = snap.me?.coins ?? null;
  const news = unreadNews(snap.unread);
  return (
    <>
      <header className={cn(BOX, 'fixed top-5 left-5 z-10 gap-3.5 py-1.5 pr-1.5 pl-4.5')}>
        <a
          href="/apps/"
          aria-label="Baldosa, all apps"
          className={cn('rounded-lg focus-ring', !user && 'pr-3')}
        >
          <img src={logo} alt="" width={101} height={26} className="block h-6.5 w-auto" />
        </a>
        {user && (
          <nav aria-label="Main" className="flex items-center">
            {place('wall', 'Wall', null, '')}
            {place(
              'tiles',
              'My tiles',
              MY_TILES_ROUTE,
              snap.me?.tiles_need_you ? 'one needs you' : '',
            )}
          </nav>
        )}
      </header>
      {user && (
        <div
          inert={covered}
          className={cn(
            BOX,
            'fixed top-5 right-5 z-10 gap-1.5 p-1.5 transition-opacity',
            covered && 'opacity-0',
          )}
        >
          <button
            type="button"
            aria-label={coinsLabel(coins)}
            aria-current={snap.activeTab === 'wallet' ? 'page' : undefined}
            className="flex h-11 items-center gap-2 rounded-tile px-3.5 text-body font-semibold tabular-nums focus-ring-inset transition-colors hover:bg-accent aria-[current=page]:bg-accent"
            onClick={() => {
              controller.openTab(COINS_ROUTE);
            }}
          >
            <BuiIcon icon="coin" className="size-5 text-brand" />
            {coins ?? '–'}
          </button>
          <button
            type="button"
            aria-label={news ? `You, ${news}` : 'You'}
            title="You"
            aria-current={snap.activeTab === 'profile' ? 'page' : undefined}
            className="relative rounded-[28%] focus-ring"
            onClick={() => {
              controller.openTab(PROFILE_ROUTE);
            }}
          >
            <BuiAvatar name={user.display_name} url={user.avatar_url} size="medium" />
            {news && <Dot />}
          </button>
        </div>
      )}
      <div className="fixed bottom-5 left-5 z-10 flex flex-col rounded-tile border bg-sidebar shadow-lg">
        <Button
          variant="ghost"
          size="icon"
          aria-label="Zoom in"
          title="Zoom in"
          onClick={() => {
            controller.zoomIn();
          }}
        >
          <BuiIcon icon="add" />
        </Button>
        <Button
          variant="ghost"
          size="icon"
          aria-label="Zoom out"
          title="Zoom out"
          onClick={() => {
            controller.zoomOut();
          }}
        >
          <BuiIcon icon="minus" />
        </Button>
      </div>
      {user && !snap.sidePanelOpen && (
        <Button
          size="lg"
          className="fixed right-5 bottom-5 z-10 w-auto px-6 shadow-lg"
          onClick={() => {
            controller.startHanging();
          }}
        >
          <BuiIcon icon="add" />
          Put up a picture
        </Button>
      )}
    </>
  );
}

/** A picture can be dropped anywhere on the wall. */
function useDrop(controller: ShellController): void {
  useEffect(() => {
    const files = (e: DragEvent) => e.dataTransfer?.types.includes('Files') ?? false;
    const over = (e: DragEvent) => {
      if (!files(e)) return;
      // Else the browser opens the file in the place of the wall.
      e.preventDefault();
      if (e.dataTransfer) e.dataTransfer.dropEffect = 'copy';
    };
    const drop = (e: DragEvent) => {
      // A field for files of its own takes it first.
      if (!files(e) || e.defaultPrevented) return;
      e.preventDefault();
      const file = e.dataTransfer?.files[0];
      // On the wall or on what is being put up; a screen with a form keeps what is typed in it.
      const at = e.target instanceof Element ? e.target : null;
      if (file && at?.closest('canvas, [data-hang]'))
        controller.dropPicture(file, e.clientX, e.clientY);
    };
    window.addEventListener('dragover', over);
    window.addEventListener('drop', drop);
    return () => {
      window.removeEventListener('dragover', over);
      window.removeEventListener('drop', drop);
    };
  }, [controller]);
}

/** On a phone: where a member can go, their coins, and putting a picture up. Visitors see the wall and the way in. */
function Dock({ snap, controller }: { snap: ShellSnapshot; controller: ShellController }) {
  if (!snap.ready || !snap.user) return null;
  const hidden = snap.sheetOpen || snap.hang.step !== null;
  const place = (
    id: TabId,
    label: string,
    icon: React.ComponentProps<typeof BuiIcon>['icon'],
    route: string | null,
    news: string,
  ) => (
    <button
      key={id}
      type="button"
      aria-current={snap.activeTab === id ? 'page' : undefined}
      aria-label={news ? `${label}, ${news}` : undefined}
      className="flex h-14 min-w-17 flex-col items-center justify-center gap-1 rounded-button px-2 text-xs font-semibold whitespace-nowrap text-muted-foreground focus-ring-inset transition-colors hover:text-foreground aria-[current=page]:bg-accent aria-[current=page]:text-foreground"
      onClick={() => {
        controller.openTab(route);
      }}
    >
      <span className="relative">
        <BuiIcon icon={icon} className="size-5.5" />
        {news && <Dot />}
      </span>
      <span>{label}</span>
    </button>
  );
  const coins = snap.me?.coins ?? null;
  return (
    <>
      <button
        type="button"
        inert={hidden}
        aria-label={coinsLabel(coins)}
        className={cn(
          'fixed top-[calc(1rem+env(safe-area-inset-top))] right-4 z-10 flex h-11 items-center gap-2 rounded-button border bg-sidebar px-3.5 text-body font-semibold tabular-nums shadow-lg focus-ring transition-opacity',
          hidden && 'pointer-events-none opacity-0',
        )}
        onClick={() => {
          controller.openTab(COINS_ROUTE);
        }}
      >
        <BuiIcon icon="coin" className="size-5 text-brand" />
        {coins ?? '–'}
      </button>
      <nav
        aria-label="Main"
        inert={hidden}
        className={cn(
          'fixed bottom-[calc(1rem+env(safe-area-inset-bottom))] left-1/2 z-10 -translate-x-1/2 transition-all duration-300',
          hidden && 'pointer-events-none translate-y-[150%] opacity-0',
        )}
      >
        <div className="flex items-center gap-1 rounded-card border bg-sidebar p-1.5 shadow-lg">
          {place('wall', 'Wall', 'grid', null, '')}
          {place(
            'tiles',
            'My tiles',
            'image',
            MY_TILES_ROUTE,
            snap.me?.tiles_need_you ? 'one needs you' : '',
          )}
          {place('profile', 'You', 'user', PROFILE_ROUTE, unreadNews(snap.unread))}
          <Button
            size="icon"
            aria-label="Put up a picture"
            title="Put up a picture"
            className="ml-1 size-14"
            onClick={() => {
              controller.startHanging();
            }}
          >
            <BuiIcon icon="add" className="size-6" />
          </Button>
        </div>
      </nav>
    </>
  );
}
