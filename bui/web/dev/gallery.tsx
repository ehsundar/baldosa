/**
 * The BUI gallery (`pnpm dev` in bui/web): every conformance fixture rendered with the current
 * components and tokens, next to what it must show. Actions are answered by a fake host: navigation
 * opens the fixture of that route when there is one, everything else becomes a toast.
 */
import { StrictMode, useEffect, useMemo, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { toast } from 'sonner';
import '../src/styles.css';
import { Toaster } from '../src/components/ui/sonner';
import { BuiEnvProvider } from '../src/render/context';
import { EditorIsland } from '../src/render/editor';
import { BuiScreen } from '../src/render/screen';
import { fakeHost } from '../src/testing/fake-host';
import { FIXTURES } from '../src/testing/fixtures';
import { DEFAULT_THEME } from '../src/protocol/types';
import { cn } from '../src/lib/utils';
import { Components } from './components';

/** The page of components, before the fixtures. */
const COMPONENTS = 'components';

const screens = FIXTURES.filter((f) => f.kind === 'screen');

function Gallery() {
  const [name, setName] = useState(() => location.hash.slice(1) || COMPONENTS);
  const current = name === COMPONENTS ? null : (screens.find((f) => f.name === name) ?? screens[0]);
  // The address bar picks the fixture (links, Back, typing a #name).
  useEffect(() => {
    const onHash = () => {
      setName(location.hash.slice(1) || COMPONENTS);
    };
    addEventListener('hashchange', onHash);
    return () => {
      removeEventListener('hashchange', onHash);
    };
  }, []);
  const host = useMemo(
    () =>
      fakeHost({
        navigate(route) {
          const f = screens.find((s) => s.doc.route === route);
          if (f) {
            history.replaceState(null, '', `#${f.name}`);
            setName(f.name);
          } else toast.message(`navigate ${route}`);
          return Promise.resolve();
        },
        postAction(actionId, body) {
          toast.message(`${actionId} ${JSON.stringify(body)}`);
          return Promise.resolve({ status: 'ok' });
        },
        toast(t) {
          toast.message(t.text);
        },
        openUrl(url) {
          toast.message(`open ${url}`);
        },
        signIn() {
          toast.message('sign in');
        },
      }),
    [],
  );
  return (
    <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands: { editor: EditorIsland } }}>
      <div className="flex min-h-svh">
        <nav className="sticky top-0 h-svh w-64 shrink-0 overflow-y-auto border-r p-2 text-sm max-sm:hidden">
          <a
            href={`#${COMPONENTS}`}
            className={cn(
              'block rounded px-2 py-1 hover:bg-accent',
              !current && 'bg-accent font-medium',
            )}
          >
            {COMPONENTS}
          </a>
          {screens.map((f) => (
            <a
              key={f.name}
              href={`#${f.name}`}
              onClick={() => {
                setName(f.name);
              }}
              className={cn(
                'block truncate rounded px-2 py-1 hover:bg-accent',
                f.name === current?.name && 'bg-accent font-medium',
                !f.conforms && 'text-warning',
              )}
            >
              {f.name}
            </a>
          ))}
        </nav>
        {!current && (
          <main className="mx-auto w-full max-w-120 p-4 sm:p-8">
            <Components />
          </main>
        )}
        {current && (
          <main className="mx-auto flex w-full max-w-2xl min-w-0 flex-col gap-4 p-4 sm:p-8">
            <p className="rounded-md bg-muted p-3 text-xs text-muted-foreground">
              {current.description}
            </p>
            <BuiScreen key={current.name} screen={current.doc} />
          </main>
        )}
      </div>
      <Toaster />
    </BuiEnvProvider>
  );
}

const el = document.getElementById('app');
if (el)
  createRoot(el).render(
    <StrictMode>
      <Gallery />
    </StrictMode>,
  );
