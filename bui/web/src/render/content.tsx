/**
 * Content components: `text`, `rich_text`, `image`, `badge`, `avatar`, `key_value`, `coin_amount`,
 * `colour_swatch`, `empty_state`, `banner`, `progress` (bui/docs/server-driven-ui.md §4.2).
 */
import { CircleAlert, CircleCheck, Info, TriangleAlert } from 'lucide-react';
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
import { ALERT_TONE, BADGE_TONE, PROGRESS_TONE, TEXT_STYLE, TEXT_TONE } from './styles';
import { BuiAvatar, Coins, DisplayValue, Swatch } from './values';

function textClass(style: unknown, tone: unknown): string {
  return cn(
    'break-words whitespace-pre-line',
    TEXT_STYLE[enumOr(style, TEXT_STYLES, 'body')],
    TEXT_TONE[enumOr(tone, TEXT_TONES, 'default')],
  );
}

export function TextNode({ node }: { node: ComponentOf<'text'> }) {
  const style = enumOr(node.style, TEXT_STYLES, 'body');
  const Tag = style === 'title' ? 'h1' : style === 'headline' ? 'h2' : 'p';
  return <Tag className={textClass(node.style, node.tone)}>{str(node.text)}</Tag>;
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
    <Tag className={textClass(node.style, node.tone)}>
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
      className={cn('w-full rounded-md object-cover', ASPECT[aspect])}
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
    <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-sm">
      {items.map((item, i) => (
        <div key={i} className="contents">
          <dt className="text-muted-foreground">{str(item.label)}</dt>
          <dd className="text-right break-words">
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
    // Never the display face: its zero reads as a letter o.
    <p className={cn(textClass(node.style, node.tone), 'font-sans')}>
      <Coins amount={num(node.amount)} theme={theme} signed={node.signed === true} />
    </p>
  );
}

export function ColourSwatchNode({ node }: { node: ComponentOf<'colour_swatch'> }) {
  const c = safeColour(node.colour);
  if (!c) return null;
  return (
    <span className="inline-flex items-center gap-2 text-sm">
      <Swatch colour={c} className="size-6" />
      <span className={typeof node.label === 'string' ? '' : 'font-mono'}>{node.label ?? c}</span>
    </span>
  );
}

export function EmptyStateNode({ node }: { node: ComponentOf<'empty_state'> }) {
  return (
    <Empty className="border border-dashed">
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
  neutral: Info,
  info: Info,
  positive: CircleCheck,
  warning: TriangleAlert,
  danger: CircleAlert,
} as const;

export function BannerNode({ node }: { node: Omit<ComponentOf<'banner'>, 'type'> }) {
  const tone = enumOr(node.tone, TONES, 'neutral');
  const Icon = TONE_ICON[tone];
  return (
    <Alert
      variant={tone === 'danger' ? 'destructive' : 'default'}
      className={ALERT_TONE[tone]}
      role={tone === 'danger' || tone === 'warning' ? 'alert' : 'status'}
    >
      <Icon aria-hidden="true" />
      {typeof node.title === 'string' && <AlertTitle>{node.title}</AlertTitle>}
      <AlertDescription>
        <p>{str(node.text)}</p>
        {isObject(node.button) && (
          <div className="mt-2">
            <ButtonNode node={{ ...node.button, type: 'button' }} />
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
    <div {...progressbar} className="flex w-full min-w-0 flex-col gap-2">
      {(label || caption) && (
        <div className="flex items-baseline justify-between gap-4 text-sm">
          <span className="min-w-0 font-medium break-words">{label}</span>
          <span className="text-right text-muted-foreground tabular-nums">{caption}</span>
        </div>
      )}
      <div className={cn('relative h-2 w-full overflow-hidden rounded-full', tone)}>
        <div className="absolute inset-0 bg-current opacity-20" />
        <div
          data-progress=""
          className="absolute inset-y-0 left-0 rounded-full bg-current"
          style={{ width: `${percent}%` }}
        />
      </div>
    </div>
  );
}
