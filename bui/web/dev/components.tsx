/** The gallery's first page: the components that no fixture shows, in every state (bui/docs/design-system.md). */
import { useState, type ReactNode } from 'react';
import { toast } from 'sonner';
import { Alert, AlertDescription, AlertTitle } from '../src/components/ui/alert';
import { Badge } from '../src/components/ui/badge';
import { Button } from '../src/components/ui/button';
import { Coin } from '../src/components/ui/coin';
import { Loading, WaitingFor } from '../src/components/ui/loading';
import { Progress } from '../src/components/ui/progress';
import { Skeleton } from '../src/components/ui/skeleton';
import { DaySquares, OutOf, PartOfWhole } from '../src/components/ui/squares';
import { DayChart, Stat } from '../src/components/ui/stat';

const LATELY = [2, 1, 0, 3, 4, 2, 5, 3, 1, 0, 2, 6, 4, 3];
const BUSY = [31, 18, 24, 40, 52, 47, 66, 38, 21, 19, 33, 71, 58, 44];

const days = (values: readonly number[]) =>
  values.map((value, i) => ({ label: `${i + 16} March`, value }));

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3">
      <h2 className="text-small font-semibold text-muted-foreground">{title}</h2>
      {children}
    </section>
  );
}

const card = 'flex flex-col gap-4 rounded-card bg-card p-5';

export function Components() {
  const [added, setAdded] = useState(7);
  return (
    <div className="flex flex-col gap-8">
      <Part title="Type">
        <p className="font-display text-moment font-semibold">Your tile is on the wall</p>
        <p className="text-title font-semibold">Add 30 days</p>
        <p className="text-body">The text people read.</p>
        <p className="text-small text-muted-foreground">The quiet small one.</p>
        <p className="flex items-center gap-2 text-count font-semibold tabular-nums">
          <Coin className="size-10" /> 1,204
        </p>
      </Part>
      <Part title="Buttons">
        <Button size="lg">Put it on the wall</Button>
        <Button size="lg" aria-busy="true" disabled>
          Put it on the wall <Loading />
        </Button>
        <Button size="lg" disabled>
          Put it on the wall
        </Button>
        <Button size="lg" variant="secondary">
          Choose another picture
        </Button>
        <Button size="lg" variant="destructive">
          Give the tile back
        </Button>
        <Button variant="quiet">Not now</Button>
      </Part>
      <Part title="Messages">
        <Alert>
          <AlertTitle>Your picture is being checked</AlertTitle>
          <AlertDescription>It is on the wall in a moment.</AlertDescription>
        </Alert>
        <Alert variant="gold">
          <AlertTitle>30 coins are yours</AlertTitle>
        </Alert>
        <Alert variant="destructive">
          <AlertTitle>Your tile has 2 days left</AlertTitle>
        </Alert>
        <div className="flex flex-wrap gap-2">
          <Badge variant="secondary">Draft</Badge>
          <Badge variant="gold">On the wall</Badge>
          <Badge variant="destructive">2 days left</Badge>
        </div>
        <Button
          variant="secondary"
          onClick={() => toast.message('Saved', { action: { label: 'Undo', onClick: () => null } })}
        >
          Show a message
        </Button>
      </Part>
      <Part title="Progress, waiting, loading">
        <div className={card} data-raised="">
          <Progress value={64} aria-label="Uploading" />
          <Progress value={30} aria-label="Uploading, stopped" className="text-destructive" />
          <Progress value={64} squares={5} aria-label="Uploading" className="w-24" />
        </div>
        <WaitingFor
          title="Putting it on the wall"
          text="This takes a few seconds."
          onRetry={() => toast.message('Again')}
        />
        <Loading />
        <Skeleton className="h-13 w-full" />
      </Part>
      <Part title="Squares">
        <div className={card} data-raised="">
          <DaySquares left={12} added={added} />
          <Button
            variant="secondary"
            onClick={() => {
              setAdded((n) => (n === 7 ? 18 : 7));
            }}
          >
            Add {added === 7 ? 18 : 7} days
          </Button>
        </div>
        <div className={card} data-raised="">
          <DaySquares left={12} line />
          <OutOf value={3} of={8} />
          <PartOfWhole value={62} of={100} />
        </div>
      </Part>
      <Part title="Stats">
        <div className={card} data-raised="">
          <div className="flex gap-4">
            <Stat value={1240} label="people saw it" change="200 more than last week" />
            <Stat value={62} label="opened it" />
            <Stat value={null} label="followed the link" />
          </div>
          <DayChart days={days(LATELY)} label="Tiles each day" first="16 March" last="Today" />
        </div>
        <div className={card} data-raised="">
          <DayChart days={days(BUSY)} label="Visits each day" first="16 March" last="Today" />
        </div>
      </Part>
    </div>
  );
}
