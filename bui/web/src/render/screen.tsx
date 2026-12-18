/**
 * One screen document (bui/docs/server-driven-ui.md §4.1): title bar with the shell's controls and the
 * screen's `toolbar`, the screen banner (action failures), `body`, and the sticky `footer`.
 */
import { useMemo, useState, type ReactNode } from 'react';
import type { Banner, Screen } from '../protocol/types';
import { ScopeProvider, ScreenScopeImpl } from './context';
import { BannerNode } from './content';
import { BuiChildren } from './node';

export interface BuiScreenProps {
  readonly screen: Screen;
  /** Shell controls before the title (Back). */
  readonly leading?: ReactNode;
  /** Shell controls after the toolbar (Close). */
  readonly trailing?: ReactNode;
  /** Hide the title row (the shell shows the title itself, e.g. in a sheet header). */
  readonly hideTitle?: boolean;
}

export function BuiScreen({ screen, leading, trailing, hideTitle = false }: BuiScreenProps) {
  const [banner, setBanner] = useState<Banner | null>(null);
  // A new document (refetch, replace) gets a new scope; the banner belongs to the old one.
  const scope = useMemo(() => new ScreenScopeImpl(screen, setBanner), [screen]);
  const hasToolbar = Array.isArray(screen.toolbar) && screen.toolbar.length > 0;
  const hasFooter = Array.isArray(screen.footer) && screen.footer.length > 0;
  const showHeader = !hideTitle || hasToolbar || leading != null || trailing != null;
  return (
    <ScopeProvider scope={scope}>
      <div className="flex min-h-0 flex-1 flex-col" data-screen={screen.id}>
        {showHeader && (
          <header className="flex min-h-12 items-center gap-1 pb-2">
            {leading}
            <h1
              tabIndex={-1}
              className="min-w-0 flex-1 truncate text-lg font-semibold tracking-tight outline-none"
            >
              {hideTitle ? '' : (screen.title ?? '')}
            </h1>
            {hasToolbar && (
              <div className="flex items-center gap-1">
                <BuiChildren nodes={screen.toolbar} />
              </div>
            )}
            {trailing}
          </header>
        )}
        <div className="flex flex-1 flex-col gap-4 pb-4">
          {banner && <BannerNode node={banner} />}
          <BuiChildren nodes={screen.body} />
        </div>
        {hasFooter && (
          <footer className="sticky bottom-0 flex flex-col gap-2 border-t bg-background/95 py-3 backdrop-blur">
            <BuiChildren nodes={screen.footer} />
          </footer>
        )}
      </div>
    </ScopeProvider>
  );
}
