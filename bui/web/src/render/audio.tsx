/**
 * The `audio` island (bui/docs/server-driven-ui.md §4.2): plays a recording that only the signed-in person may hear, so
 * it is fetched with their access token, and only once they want to hear it.
 */
import { BuiIcon } from './icons';
import { useEffect, useState } from 'react';
import { Button } from '../components/ui/button';
import { useBuiEnv, type IslandProps } from './context';

interface AudioProps {
  readonly src: string;
  readonly label: string;
}

export function AudioIsland({ props }: IslandProps<AudioProps>) {
  const { host } = useBuiEnv();
  const [url, setUrl] = useState<string | null>(null);
  const [state, setState] = useState<'idle' | 'loading' | 'failed'>('idle');

  // The browser keeps the recording until it is told to let go
  useEffect(() => {
    if (!url) return;
    return () => {
      URL.revokeObjectURL(url);
    };
  }, [url]);

  if (url)
    return <audio controls autoPlay src={url} aria-label={props.label} className="h-10 w-full" />;

  const load = async () => {
    setState('loading');
    try {
      setUrl(URL.createObjectURL(await host.fetchFile(props.src)));
    } catch {
      setState('failed');
    }
  };
  return (
    <Button variant="secondary" disabled={state === 'loading'} onClick={() => void load()}>
      <BuiIcon icon="play" aria-hidden />{' '}
      {state === 'failed' ? `${props.label}: try again` : props.label}
    </Button>
  );
}
