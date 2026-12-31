/**
 * Content components: `text`, `rich_text`, `image`, `badge`, `avatar`, `key_value`, `coin_amount`,
 * `colour_swatch`, `empty_state`, `banner`, `progress`, `squares`, `stats`,
 * `day_chart` (bui/docs/server-driven-ui.md §4.2).
 */
import { Alert, AlertDescription, AlertTitle } from '../components/ui/alert';
import { Badge } from '../components/ui/badge';
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '../components/ui/empty';
import { Progress } from '../components/ui/progress';
import { DaySquares, OutOf, PartOfWhole } from '../components/ui/squares';
import { Meter } from '../components/ui/meter';
import { DayChart, Stat } from '../components/ui/stat';
import { Transcript } from '../components/ui/transcript';
import { cn } from '../lib/utils';
import { safeColour } from '../protocol/format';
import { safeMediaUrl } from '../protocol/media';
import {
  TEXT_STYLES,
  TEXT_TONES,
  TONES,
  enumOr,
  isObject,
  num,
  str,
  type ComponentOf,
} from '../protocol/types';
import { useAction, useTheme } from './context';
import { BuiIcon, knownIcon } from './icons';
import { ButtonNode } from './interactive';
import { ALERT_TONE, BADGE_TONE, PROGRESS_TONE, TEXT_TONE, textStyle } from './styles';
import { BuiAvatar, Coins, DisplayValue, Swatch } from './values';

function textClass(style: unknown, tone: unknown, text: string): string {
  return cn(
    'break-words whitespace-pre-line',
    textStyle(enumOr(style, TEXT_STYLES, 'body'), text),
    TEXT_TONE[enumOr(tone, TEXT_TONES, 'default')],
  );
}

export function TextNode({ node }: { node: ComponentOf<'text'> }) {
  const style = enumOr(node.style, TEXT_STYLES, 'body');
  const Tag = style === 'title' ? 'h1' : style === 'headline' ? 'h2' : 'p';
  const text = str(node.text);
  return <Tag className={textClass(node.style, node.tone, text)}>{text}</Tag>;
}

function SpanLink({ action, children }: { action: unknown; children: React.ReactNode }) {
  const [run] = useAction();
  return (
    <button
      type="button"
      data-bui-link=""
      className="cursor-pointer text-brand underline underline-offset-4 hover:opacity-80"
      onClick={() => void run(action)}
    >
      {children}
    </button>
  );
}

export function RichTextNode({ node }: { node: ComponentOf<'rich_text'> }) {
  const spans = Array.isArray(node.spans) ? node.spans : [];
  const style = enumOr(node.style, TEXT_STYLES, 'body');
  const Tag = style === 'title' ? 'h1' : style === 'headline' ? 'h2' : 'p';
  return (
    <Tag className={textClass(node.style, node.tone, spans.map((s) => str(s.text)).join(''))}>
      {spans.map((s, i) => {
        let el: React.ReactNode = str(s.text);
        if (s.code)
          el = <code className="rounded bg-muted px-1 py-0.5 font-mono text-[0.9em]">{el}</code>;
        if (s.strike) el = <s>{el}</s>;
        if (s.bold) el = <strong className="font-semibold">{el}</strong>;
        if (s.italic) el = <em>{el}</em>;
        if (isObject(s.link)) el = <SpanLink action={s.link}>{el}</SpanLink>;
        return <span key={i}>{el}</span>;
      })}
    </Tag>
  );
}

const ASPECT = { square: 'aspect-square', wide: 'aspect-video', original: '' } as const;

export function ImageNode({ node }: { node: ComponentOf<'image'> }) {
  const src = safeMediaUrl(node.url);
  const aspect = enumOr(node.aspect, ['square', 'wide', 'original'] as const, 'original');
  const placeholder = safeColour(node.placeholder);
  if (!src) return null;
  return (
    <img
      src={src}
      alt={str(node.alt)}
      loading="lazy"
      decoding="async"
      className={cn('w-full rounded-lg object-cover', ASPECT[aspect])}
      style={placeholder ? { backgroundColor: placeholder } : undefined}
    />
  );
}

export function BadgeNode({ node }: { node: ComponentOf<'badge'> }) {
  return <Badge {...BADGE_TONE[enumOr(node.tone, TONES, 'neutral')]}>{str(node.text)}</Badge>;
}

export function AvatarNode({ node }: { node: ComponentOf<'avatar'> }) {
  const size = enumOr(node.size, ['small', 'medium', 'large'] as const, 'medium');
  return <BuiAvatar name={str(node.name)} url={node.url} size={size} />;
}

export function KeyValueNode({ node }: { node: ComponentOf<'key_value'> }) {
  const theme = useTheme();
  const items = Array.isArray(node.items) ? node.items : [];
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2.5 text-body">
      {items.map((item, i) => (
        <div key={i} className="contents">
          <dt className="text-muted-foreground">{str(item.label)}</dt>
          <dd className="text-right font-medium break-words">
            <DisplayValue value={item.value} theme={theme} />
          </dd>
        </div>
      ))}
    </dl>
  );
}

export function CoinAmountNode({ node }: { node: ComponentOf<'coin_amount'> }) {
  const theme = useTheme();
  return (
    <p
      className={
        // The balance: the one large number of a screen.
        node.style === 'title'
          ? cn('text-count font-semibold', TEXT_TONE[enumOr(node.tone, TEXT_TONES, 'default')])
          : textClass(node.style, node.tone, '')
      }
    >
      <Coins amount={num(node.amount)} theme={theme} signed={node.signed === true} />
    </p>
  );
}

export function ColourSwatchNode({ node }: { node: ComponentOf<'colour_swatch'> }) {
  const c = safeColour(node.colour);
  if (!c) return null;
  return (
    <span className="inline-flex items-center gap-2 text-body">
      <Swatch colour={c} className="size-6" />
      <span className={typeof node.label === 'string' ? '' : 'font-mono'}>{node.label ?? c}</span>
    </span>
  );
}

export function EmptyStateNode({ node }: { node: ComponentOf<'empty_state'> }) {
  return (
    <Empty>
      <EmptyHeader>
        {knownIcon(node.icon) && (
          <EmptyMedia variant="icon">
            <BuiIcon icon={node.icon} />
          </EmptyMedia>
        )}
        <EmptyTitle>{str(node.title)}</EmptyTitle>
        {typeof node.message === 'string' && <EmptyDescription>{node.message}</EmptyDescription>}
      </EmptyHeader>
      {isObject(node.button) && (
        <EmptyContent>
          <ButtonNode node={{ ...node.button, type: 'button' }} />
        </EmptyContent>
      )}
    </Empty>
  );
}

const TONE_ICON = {
  neutral: 'info',
  info: 'info',
  positive: 'check',
  warning: 'warning',
  danger: 'warning',
} as const;

export function BannerNode({ node }: { node: Omit<ComponentOf<'banner'>, 'type'> }) {
  const tone = enumOr(node.tone, TONES, 'neutral');
  return (
    <Alert
      variant={ALERT_TONE[tone]}
      data-tone={tone}
      role={tone === 'danger' || tone === 'warning' ? 'alert' : 'status'}
    >
      <BuiIcon icon={TONE_ICON[tone]} aria-hidden="true" />
      {typeof node.title === 'string' && <AlertTitle>{node.title}</AlertTitle>}
      <AlertDescription>
        <p>{str(node.text)}</p>
        {isObject(node.button) && (
          <div className="mt-2">
            <ButtonNode node={{ ...node.button, type: 'button' }} size="default" />
          </div>
        )}
      </AlertDescription>
    </Alert>
  );
}

const RING_WIDTH = 8;

/** The label and caption are the accessible name: a progressbar's own content is presentational. */
export function ProgressNode({ node }: { node: ComponentOf<'progress'> }) {
  const max = Math.max(1, typeof node.max === 'number' ? num(node.max) : 100);
  const value = Math.min(max, Math.max(0, num(node.value)));
  const percent = (value / max) * 100;
  const label = str(node.label).trim();
  const caption = str(node.caption).trim();
  const ring = enumOr(node.style, ['bar', 'ring'] as const, 'bar') === 'ring';
  const tone = PROGRESS_TONE[enumOr(node.tone, ['accent', ...TONES] as const, 'accent')];
  const progressbar = {
    role: 'progressbar',
    'aria-label': [label, caption].filter(Boolean).join(', ') || 'Progress',
    'aria-valuemin': 0,
    'aria-valuemax': max,
    'aria-valuenow': value,
  };

  if (ring) {
    const circle = {
      cx: 50,
      cy: 50,
      r: 50 - RING_WIDTH / 2,
      fill: 'none',
      stroke: 'currentColor',
      strokeWidth: RING_WIDTH,
    };
    return (
      <div {...progressbar} className="relative size-40 shrink-0">
        <svg viewBox="0 0 100 100" aria-hidden="true" className={cn('size-full -rotate-90', tone)}>
          <circle {...circle} className="opacity-20" />
          {percent > 0 && (
            <circle
              {...circle}
              data-progress=""
              pathLength={100}
              strokeDasharray={`${percent} 100`}
            />
          )}
        </svg>
        <div className="absolute inset-0 flex flex-col items-center justify-center px-6 text-center">
          {label && (
            <span className="max-w-full truncate text-2xl font-semibold tracking-tight tabular-nums">
              {label}
            </span>
          )}
          {caption && (
            <span className="max-w-full truncate text-xs text-muted-foreground">{caption}</span>
          )}
        </div>
      </div>
    );
  }

  return (
    <div className="flex w-full min-w-0 flex-col gap-2.5">
      {(label || caption) && (
        <div aria-hidden="true" className="flex items-baseline justify-between gap-4 text-body">
          <span className="min-w-0 font-medium break-words">{label}</span>
          <span className="text-right font-semibold tabular-nums">{caption}</span>
        </div>
      )}
      <Progress value={value} max={max} aria-label={progressbar['aria-label']} className={tone} />
    </div>
  );
}

/** `squares` (BUI 1.6): the words are the accessible name. */
export function SquaresNode({ node }: { node: ComponentOf<'squares'> }) {
  const value = num(node.value);
  const total = num(node.total);
  const label = str(node.label);
  switch (enumOr(node.style, ['days', 'line', 'each', 'share'] as const, 'days')) {
    case 'each':
      return <OutOf value={value} of={total} aria-label={label} />;
    case 'share':
      return <PartOfWhole value={value} of={total} aria-label={label} />;
    case 'line':
      return <DaySquares line left={value} aria-label={label} />;
    case 'days':
      return <DaySquares left={value} added={num(node.added)} total={total} aria-label={label} />;
  }
}

/** `stats` (BUI 1.6): one to three numbers side by side. */
export function StatsNode({ node }: { node: ComponentOf<'stats'> }) {
  const items = Array.isArray(node.items) ? node.items.filter(isObject) : [];
  return (
    <div className="flex items-start gap-4">
      {items.map((item, i) => (
        <Stat
          key={i}
          value={str(item.value)}
          label={str(item.label)}
          change={typeof item.change === 'string' ? item.change : undefined}
        />
      ))}
    </div>
  );
}

/** `day_chart` (BUI 1.6). */
export function DayChartNode({ node }: { node: ComponentOf<'day_chart'> }) {
  const days = Array.isArray(node.days) ? node.days.filter(isObject) : [];
  return (
    <DayChart
      label={str(node.label)}
      first={str(node.first)}
      last={str(node.last)}
      days={days.map((d) => ({ label: str(d.label), value: Math.max(0, num(d.value)) }))}
    />
  );
}

/** `meter` (BUI 1.9). */
export function MeterNode({ node }: { node: ComponentOf<'meter'> }) {
  return (
    <Meter
      label={str(node.label)}
      value={num(node.value)}
      max={typeof node.max === 'number' ? num(node.max) : 100}
      className={PROGRESS_TONE[enumOr(node.tone, ['accent', ...TONES] as const, 'accent')]}
    />
  );
}

/** `transcript` (BUI 1.9). */
export function TranscriptNode({ node }: { node: ComponentOf<'transcript'> }) {
  const lines = Array.isArray(node.lines) ? node.lines.filter(isObject) : [];
  return (
    <Transcript
      label={str(node.label)}
      lines={lines.map((l) => ({ text: str(l.text), at: str(l.at) }))}
      open={str(node.open)}
      empty={str(node.empty)}
    />
  );
}
