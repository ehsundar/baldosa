import * as React from 'react';
import { cn } from '../../lib/utils';
import { formatTime } from '../../protocol/format';

/** What was said, oldest first, with the time of day beside each line and the words that may still change after them. */
function Transcript({
  label,
  lines,
  open = '',
  empty = '',
  className,
  ...props
}: Omit<React.ComponentProps<'ol'>, 'children'> & {
  /** The accessible name. */
  label: string;
  lines: readonly { readonly text: string; readonly at?: string }[];
  open?: string;
  empty?: string;
}) {
  if (lines.length === 0 && open === '') {
    return <p className="text-muted-foreground">{empty}</p>;
  }
  return (
    <ol
      aria-label={label}
      data-slot="transcript"
      className={cn('flex flex-col gap-3', className)}
      {...props}
    >
      {lines.map((line, i) => (
        <li key={i} className="flex gap-3">
          {line.at && (
            <time
              dateTime={line.at}
              className="w-12 shrink-0 pt-0.5 text-small text-muted-foreground tabular-nums"
            >
              {formatTime(line.at)}
            </time>
          )}
          {/* Each line in the direction of its own script. */}
          <p dir="auto" className="min-w-0 flex-1 break-words whitespace-pre-line">
            {line.text}
          </p>
        </li>
      ))}
      {open !== '' && (
        <li dir="auto" className="break-words text-muted-foreground">
          {open}
        </li>
      )}
    </ol>
  );
}

export { Transcript };
