/**
 * `embed` (BUI 1.2, ADR-0021): the `body` of the screen at `route`, fetched from the same API as the
 * enclosing screen (in the admin site also from another app's, ADR-0072) and drawn in place. Content from the CMS reaches every app this way, through the
 * gateway's `/pages/` mount. One level only: an `embed` inside embedded content renders its fallback.
 * A skeleton shows while it loads; any failure shows the fallback. A refetched host screen (a new node)
 * refetches the embed, keeping the old content on screen meanwhile.
 */
import { createContext, useContext, useEffect, useState } from 'react';
import { Skeleton } from '../components/ui/skeleton';
import type { ComponentOf, Screen } from '../protocol/types';
import { useBuiEnv } from './context';
import { BuiChildren, BuiNode } from './node';

const InsideEmbed = createContext(false);

type State =
  | { readonly kind: 'loading' }
  | { readonly kind: 'shown'; readonly screen: Screen }
  | { readonly kind: 'failed' };

export function EmbedNode({ node }: { node: ComponentOf<'embed'> }) {
  const nested = useContext(InsideEmbed);
  const { host } = useBuiEnv();
  const [state, setState] = useState<State>({ kind: 'loading' });
  const route = typeof node.route === 'string' ? node.route : null;

  useEffect(() => {
    if (nested || route === null) return undefined;
    let live = true;
    host.fetchScreen(route).then(
      (screen) => {
        if (live) setState({ kind: 'shown', screen });
      },
      () => {
        if (live) setState((s) => (s.kind === 'shown' ? s : { kind: 'failed' }));
      },
    );
    return () => {
      live = false;
    };
  }, [host, nested, route, node]);

  if (nested || route === null || state.kind === 'failed') return <BuiNode node={node.fallback} />;
  if (state.kind === 'loading')
    return (
      <div className="flex flex-col gap-2" aria-busy="true" data-embed={route}>
        <Skeleton className="h-5 w-2/3" />
        <Skeleton className="h-4 w-full" />
        <Skeleton className="h-4 w-5/6" />
      </div>
    );
  return (
    <InsideEmbed.Provider value={true}>
      <div className="flex flex-col gap-4" data-embed={route}>
        <BuiChildren nodes={state.screen.body} />
      </div>
    </InsideEmbed.Provider>
  );
}
