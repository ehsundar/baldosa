/**
 * One screen document (bui/docs/server-driven-ui.md §4.1): title bar with the shell's controls and the
 * screen's `toolbar`, the screen banner (action failures), `body`, and the sticky `footer`.
 */
import { useMemo, useState, type ReactNode } from 'react';
import { cn } from '../lib/utils';
import { str, type Banner, type Screen } from '../protocol/types';
import { textStyle } from './styles';
import { ScopeProvider, ScreenScopeImpl } from './context';
import { BannerNode } from './content';
import { BuiChildren } from './node';
import { screenDocument, useScreenDocument } from './document';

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
  const doc = useMemo(() => screenDocument(screen.document), [screen.document]);
  useScreenDocument(doc);
  // A moment that matters says so where others have their name.
  const first = Array.isArray(screen.body) ? screen.body[0] : undefined;
  const moment =
    !hideTitle && !screen.title && first?.type === 'text' && first.style === 'title'
      ? str(first.text)
      : null;
  return (
    <ScopeProvider scope={scope}>
      <div className="flex min-h-0 flex-1 flex-col" data-screen={screen.id}>
        {showHeader && (
          <header
            className={cn(
              'flex min-h-12 gap-3 pb-2',
              moment === null ? 'items-center' : 'items-start',
            )}
            data-bui-chrome=""
            data-sheet-bar=""
          >
            {leading}
            <h1
              tabIndex={-1}
              className={cn(
                'min-w-0 flex-1 outline-none',
                moment === null ? 'truncate text-title font-semibold' : textStyle('title', moment),
              )}
            >
              {moment ?? (hideTitle ? '' : (screen.title ?? ''))}
            </h1>
            {hasToolbar && (
              <div className="flex items-center gap-2">
                <BuiChildren nodes={screen.toolbar} />
              </div>
            )}
            {trailing}
          </header>
        )}
        <div
          className="flex flex-1 flex-col gap-4 pb-4"
          // A document's body is what prints (styles.css); `paper` draws it as the sheet.
          data-bui-sheet={doc?.look}
        >
          {banner && <BannerNode node={banner} />}
          <BuiChildren nodes={moment === null ? screen.body : screen.body?.slice(1)} />
        </div>
        {hasFooter && (
          <footer
            className="sticky bottom-[var(--bui-tab-bar,0px)] flex flex-col gap-2.5 bg-background/95 py-3 backdrop-blur"
            data-bui-chrome=""
          >
            <BuiChildren nodes={screen.footer} />
          </footer>
        )}
      </div>
    </ScopeProvider>
  );
}
