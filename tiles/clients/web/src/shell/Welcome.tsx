/**
 * "A wall anyone can hang a picture on": what a visitor who has looked for a while is told, once per
 * device (`WelcomeClock`). Any way of closing it closes it for good.
 */
import { BuiIcon, type Component, type Screen } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { useClosing } from '@ehsandar/bui/hooks/use-closing';
import type { ReportCover } from './covers';
import { HangSheet, Moment } from './hang/Hang';

/** The heading and the text of a CMS page; `null` when it has something else. */
export function wordsOf(page: Screen | null): { title: string; text: string } | null {
  const [title, text] = (page?.body ?? []).map(plain).filter((t) => t !== '');
  return title && text ? { title, text } : null;
}

function plain(node: Component): string {
  if (node.type === 'text') return node.text;
  if (node.type !== 'rich_text') return '';
  return node.spans.map((s) => s.text).join('');
}

export function Welcome({
  open,
  wide,
  days,
  words,
  onClose,
  onFind,
  report,
}: {
  open: boolean;
  wide: boolean;
  /** Days on the wall that cost a new person nothing. */
  days: number;
  /** What the CMS says (`blocks/welcome`): a heading, then a line or two. */
  words: Screen | null;
  onClose: () => void;
  onFind: () => void;
  report: ReportCover;
}) {
  const [shown] = useClosing(open ? ['welcome'] : [], (k) => k);
  if (!shown) return null;
  const { title, text } = wordsOf(days > 0 ? words : null) ?? {
    title: 'A wall anyone can hang a picture on',
    text: days > 0 ? `Pick a free tile. Your first ${days} days are on us.` : 'Pick a free tile.',
  };
  if (wide)
    return (
      <section
        aria-label={title}
        data-state={shown.open ? 'open' : 'closed'}
        inert={!shown.open}
        className="fixed bottom-8 left-1/2 z-20 flex w-[min(45rem,calc(100%-2.5rem))] -translate-x-1/2 items-center gap-6 rounded-sheet border bg-background p-6 shadow-lg transition-opacity duration-200 data-[state=closed]:opacity-0"
      >
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <h1 className="font-display text-moment font-semibold text-balance">{title}</h1>
          <p className="text-body text-muted-foreground">{text}</p>
        </div>
        <Button size="lg" className="w-auto" onClick={onFind}>
          Find a free tile
        </Button>
        <Button variant="secondary" size="icon" aria-label="Close" onClick={onClose}>
          <BuiIcon icon="close" />
        </Button>
      </section>
    );
  return (
    <HangSheet
      label={title}
      open={shown.open}
      wide={false}
      report={report}
      onClose={onClose}
      closeButton
    >
      <div className="pr-14">
        <Moment title={title}>{text}</Moment>
      </div>
      <Button size="lg" onClick={onFind}>
        Find a free tile
      </Button>
    </HangSheet>
  );
}
