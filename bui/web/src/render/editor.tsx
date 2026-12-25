/** The `editor` island, fetched only when a screen has one: readers never load it. */
import { Suspense, lazy } from 'react';
import { Skeleton } from '../components/ui/skeleton';
import type { EditorProps } from '../gen/bui';
import type { IslandProps } from './context';

const Loaded = lazy(() => import('../editor/island').then((m) => ({ default: m.EditorIsland })));

export function EditorIsland(props: IslandProps<EditorProps>) {
  return (
    <Suspense
      fallback={
        <div aria-busy="true" className="flex flex-col gap-3">
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-2/3" />
        </div>
      }
    >
      <Loaded {...props} />
    </Suspense>
  );
}
