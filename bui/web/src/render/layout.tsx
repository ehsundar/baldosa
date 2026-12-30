/**
 * Layout components: `vstack`, `hstack`, `section`, `list` (with pagination), `row`, `spacer`,
 * `divider`, `card` (bui/docs/server-driven-ui.md §4.2), on shadcn's Item, Card and Separator.
 */
import { createContext, useContext, useEffect, useRef, useState } from 'react';
import { Badge } from '../components/ui/badge';
import { Card, CardContent } from '../components/ui/card';
import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemMedia,
  ItemSeparator,
  ItemTitle,
} from '../components/ui/item';
import { Separator } from '../components/ui/separator';
import { Skeleton } from '../components/ui/skeleton';
import { Button } from '../components/ui/button';
import { Checkbox } from '../components/ui/checkbox';
import { cn } from '../lib/utils';
import { safeColour } from '../protocol/format';
import { safeMediaUrl } from '../protocol/media';
import {
  ALIGNS,
  SPACINGS,
  TEXT_TONES,
  TONES,
  enumOr,
  isObject,
  str,
  type ComponentOf,
  type RowData,
} from '../protocol/types';
import { useAction, useBuiEnv, useTheme } from './context';
import { BuiIcon } from './icons';
import { BuiChildren, BuiNode } from './node';
import { BADGE_TONE, TEXT_TONE } from './styles';
import { BuiAvatar, DisplayValue, Swatch } from './values';

export const GAP = {
  none: 'gap-0',
  xs: 'gap-1',
  s: 'gap-2',
  m: 'gap-3',
  l: 'gap-5',
  xl: 'gap-8',
} as const;
const ALIGN = { start: 'items-start', centre: 'items-center', end: 'items-end' } as const;
const H_ALIGN = { start: 'items-start', centre: 'items-center', end: 'items-end' } as const;

/** Inside a section's box: rows, lists and empty states draw none of their own (one box deep). */
export const InBox = createContext(false);

export function StackNode({ node }: { node: ComponentOf<'vstack'> | ComponentOf<'hstack'> }) {
  const spacing = enumOr(node.spacing, SPACINGS, 'm');
  const align = enumOr(node.align, ALIGNS, 'start');
  const horizontal = node.type === 'hstack';
  return (
    <div
      className={cn(
        'bui-stack flex min-w-0',
        // Every hstack wraps on the web, so `wrap` (BUI 1.3) changes nothing here.
        horizontal ? 'flex-row flex-wrap' : 'flex-col',
        GAP[spacing],
        horizontal ? H_ALIGN[align] : align === 'start' ? 'items-stretch' : ALIGN[align],
      )}
    >
      <BuiChildren nodes={node.children} />
    </div>
  );
}

/** A section that is closed until somebody opens it: questions and their answers. */
function FoldedSection({ node }: { node: ComponentOf<'section'> }) {
  return (
    <details className="group border-b border-border last:border-b-0">
      <summary className="flex min-h-15 cursor-pointer list-none items-center gap-3 py-3 text-body font-medium [&::-webkit-details-marker]:hidden">
        <span className="flex-1">{str(node.title)}</span>
        <span className="text-muted-foreground group-open:hidden">
          <BuiIcon icon="add" />
        </span>
        <span className="hidden text-muted-foreground group-open:block">
          <BuiIcon icon="minus" />
        </span>
      </summary>
      <div className="flex flex-col gap-3 pb-4 text-muted-foreground">
        <BuiChildren nodes={node.children} />
        {typeof node.footer === 'string' && <p className="text-small">{node.footer}</p>}
      </div>
    </details>
  );
}

export function SectionNode({ node }: { node: ComponentOf<'section'> }) {
  if (node.folded === true && typeof node.title === 'string') return <FoldedSection node={node} />;
  return <OpenSection node={node} />;
}

function OpenSection({ node }: { node: ComponentOf<'section'> }) {
  const inBox = useContext(InBox);
  const children: readonly unknown[] = Array.isArray(node.children) ? node.children : [];
  const hasChildren = children.length > 0;
  // Cards are boxes already: a section of nothing else only gives them a title.
  const boxed = !inBox && hasChildren && !children.every((c) => isObject(c) && c.type === 'card');
  return (
    <section className="flex flex-col gap-2">
      {typeof node.title === 'string' && <h2 className="text-small font-semibold">{node.title}</h2>}
      {hasChildren && (
        <InBox.Provider value={inBox || boxed}>
          <div
            className={cn(
              'flex flex-col gap-4 text-card-foreground',
              boxed && 'overflow-hidden rounded-card bg-card p-4',
            )}
            data-raised={boxed ? '' : undefined}
          >
            <BuiChildren nodes={node.children} />
          </div>
        </InBox.Provider>
      )}
      {typeof node.footer === 'string' && (
        <p className="text-small text-muted-foreground">{node.footer}</p>
      )}
    </section>
  );
}

function RowLeading({ row }: { row: RowData }) {
  const l: unknown = row.leading;
  if (!isObject(l)) return null;
  switch (l.type) {
    case 'icon':
      return (
        <ItemMedia variant="icon">
          <BuiIcon icon={l.icon} />
        </ItemMedia>
      );
    case 'image': {
      const src = safeMediaUrl(l.url);
      return src ? (
        <ItemMedia variant="image" className={l.large === true ? 'size-19 rounded-lg' : ''}>
          <img src={src} alt={str(l.alt)} loading="lazy" />
        </ItemMedia>
      ) : null;
    }
    case 'avatar':
      return (
        <ItemMedia>
          <BuiAvatar name={str(l.name)} url={l.url} size="small" />
        </ItemMedia>
      );
    case 'colour': {
      const c = safeColour(l.colour);
      return c ? (
        <ItemMedia>
          <Swatch colour={c} className="size-6" />
        </ItemMedia>
      ) : null;
    }
    default:
      // `check` is drawn by RowCheck, outside the row's button.
      return null;
  }
}

/** Checkbox colours per tone (a task's priority). */
const CHECK_TONE = {
  neutral: '',
  info: 'border-info data-[state=checked]:border-info data-[state=checked]:bg-info',
  positive: 'border-success data-[state=checked]:border-success data-[state=checked]:bg-success',
  warning: 'border-warning data-[state=checked]:border-warning data-[state=checked]:bg-warning',
  danger:
    'border-destructive data-[state=checked]:border-destructive data-[state=checked]:bg-destructive',
} as const;

/**
 * The `check` row leading (BUI 1.1): ticks at once, then runs its action; the server's answer (a
 * refetch) settles the real state.
 */
function RowCheck({ row, check }: { row: RowData; check: Record<string, unknown> }) {
  const [run, busy] = useAction();
  const server = check.checked === true;
  const [ticked, setTicked] = useState(server);
  const [shown, setShown] = useState(server);
  if (shown !== server) {
    setShown(server);
    setTicked(server);
  }
  return (
    <ItemMedia className="self-center">
      <Checkbox
        checked={ticked}
        disabled={busy}
        aria-label={row.a11y_label ?? row.title}
        className={cn('rounded-full', CHECK_TONE[enumOr(check.tone, TONES, 'neutral')])}
        onCheckedChange={(v) => {
          setTicked(v === true);
          void run(check.action);
        }}
      />
    </ItemMedia>
  );
}

const INDENT = ['', 'ml-6', 'ml-12', 'ml-18', 'ml-24'] as const;

function RowTrailing({ row }: { row: RowData }) {
  const theme = useTheme();
  const t: unknown = row.trailing;
  if (!isObject(t)) return null;
  switch (t.type) {
    case 'text':
      return (
        <span className={cn('text-body', TEXT_TONE[enumOr(t.tone, TEXT_TONES, 'default')])}>
          {str(t.text)}
        </span>
      );
    case 'value':
      return (
        <span className="text-body font-semibold">
          <DisplayValue value={t.value} theme={theme} signedCoins />
        </span>
      );
    case 'badge':
      return <Badge {...BADGE_TONE[enumOr(t.tone, TONES, 'neutral')]}>{str(t.text)}</Badge>;
    default:
      return null;
  }
}

/** One row (also used for `list.rows`, which carry no `type`). */
export function Row({
  row,
  variant = 'default',
}: {
  row: RowData;
  variant?: 'default' | 'outline';
}) {
  const [run, busy] = useAction();
  const action: unknown = row.action;
  const check: unknown = row.leading;
  const hasCheck = isObject(check) && check.type === 'check';
  const badges = Array.isArray(row.badges) ? row.badges : [];
  const indent = INDENT[Math.min(Math.max(Math.trunc(row.indent ?? 0) || 0, 0), 4)];
  const content = (
    <>
      <RowLeading row={row} />
      <ItemContent className="min-w-0">
        <ItemTitle className="break-words">{row.title}</ItemTitle>
        {typeof row.subtitle === 'string' && <ItemDescription>{row.subtitle}</ItemDescription>}
        {badges.length > 0 && (
          <div className="flex flex-wrap gap-1 pt-0.5">
            {badges.map((b, i) => (
              <Badge key={i} {...BADGE_TONE[enumOr(b.tone, TONES, 'neutral')]}>
                {str(b.text)}
              </Badge>
            ))}
          </div>
        )}
      </ItemContent>
      <ItemActions>
        <RowTrailing row={row} />
        {isObject(action) && action.type === 'navigate' && (
          <BuiIcon
            icon="chevron_right"
            className="size-4 text-muted-foreground"
            aria-hidden="true"
          />
        )}
        {isObject(action) && action.type === 'open_url' && (
          <BuiIcon
            icon="external"
            className="size-4 text-muted-foreground"
            aria-label="Opens in a new tab"
          />
        )}
      </ItemActions>
    </>
  );
  const checkBox = hasCheck ? <RowCheck row={row} check={check} /> : null;
  if (!isObject(action)) {
    return (
      <Item
        variant={variant}
        size="sm"
        className={indent}
        {...(row.a11y_label ? { role: 'group', 'aria-label': row.a11y_label } : {})}
      >
        {checkBox}
        {content}
      </Item>
    );
  }
  const button = (
    <button
      type="button"
      className={cn(
        'flex min-w-0 flex-1 cursor-pointer items-center gap-3.5 text-left focus-ring-inset disabled:opacity-60',
        !hasCheck && 'w-full',
      )}
      aria-label={row.a11y_label ?? undefined}
      // For shells that show what a row is about while it is pointed at.
      data-leads-to={action.type === 'navigate' ? str(action.route) : undefined}
      disabled={busy}
      onClick={() => void run(action)}
    >
      {content}
    </button>
  );
  // A checkbox cannot sit inside the row's button: they stand side by side.
  return (
    <Item variant={variant} size="sm" className={cn('hover:bg-secondary/50', indent)}>
      {checkBox}
      {button}
    </Item>
  );
}

/** In a box, a row reaches its edges and has no border: the box and the space around it are enough. */
const BLEED = '-mx-4 -my-3';
/** Rows next to each other touch and do not overlap: less than half the box's gap (`gap-4`). */
const ROW_BLEED = '-mx-4 -my-2';

export function RowNode({ node }: { node: ComponentOf<'row'> }) {
  const inBox = useContext(InBox);
  return inBox ? (
    <div className={ROW_BLEED}>
      <Row row={node} />
    </div>
  ) : (
    <div data-raised="">
      <Row row={node} variant="outline" />
    </div>
  );
}

/** Skeleton rows shown while a page loads (`placeholder_rows`). */
export const DEFAULT_PLACEHOLDER_ROWS = 3;

/** Finds the first `list` with `id` anywhere in a component tree. */
export function findList(nodes: unknown, id: string): ComponentOf<'list'> | null {
  if (!Array.isArray(nodes)) return null;
  for (const n of nodes) {
    if (!isObject(n)) continue;
    if (n.type === 'list' && n.id === id) return n as unknown as ComponentOf<'list'>;
    for (const key of ['children', 'body', 'footer']) {
      const found = findList(n[key], id);
      if (found) return found;
    }
  }
  return null;
}

export function ListNode({ node }: { node: ComponentOf<'list'> }) {
  const inBox = useContext(InBox);
  const { host } = useBuiEnv();
  const [rows, setRows] = useState<RowData[]>(() => (Array.isArray(node.rows) ? node.rows : []));
  const [next, setNext] = useState<string | null>(typeof node.next === 'string' ? node.next : null);
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const end = useRef<HTMLDivElement | null>(null);

  // A refetched screen brings a new list: start again from its rows.
  const [shown, setShown] = useState(node);
  if (shown !== node) {
    setShown(node);
    setRows(Array.isArray(node.rows) ? node.rows : []);
    setNext(typeof node.next === 'string' ? node.next : null);
    setFailed(false);
  }

  const loadNext = async () => {
    const id = node.id;
    if (next === null || loading || typeof id !== 'string') return;
    setLoading(true);
    setFailed(false);
    try {
      const screen = await host.fetchScreen(next);
      const page = findList(screen.body, id);
      setRows((r) => [...r, ...(page?.rows ?? [])]);
      setNext(typeof page?.next === 'string' ? page.next : null);
    } catch {
      setFailed(true);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    const el = end.current;
    if (!el || next === null || failed || typeof IntersectionObserver === 'undefined')
      return undefined;
    const observer = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) void loadNext();
    });
    observer.observe(el);
    return () => {
      observer.disconnect();
    };
  });

  if (rows.length === 0 && next === null) return node.empty ? <BuiNode node={node.empty} /> : null;
  const placeholders = node.placeholder_rows ?? DEFAULT_PLACEHOLDER_ROWS;
  return (
    <div className="flex flex-col gap-2">
      <ItemGroup
        className={inBox ? BLEED : 'overflow-hidden rounded-card bg-card'}
        data-raised=""
        aria-busy={loading}
      >
        {rows.map((r, i) => (
          <div key={r.id ?? i}>
            {i > 0 && <ItemSeparator />}
            <Row row={r} />
          </div>
        ))}
        {loading &&
          Array.from({ length: placeholders }, (_, i) => (
            <div key={`s${i}`} className="px-4 py-3" aria-hidden="true">
              <Skeleton className="h-5 w-2/3" />
            </div>
          ))}
      </ItemGroup>
      {next !== null && !loading && (
        <div ref={end}>
          {failed && (
            <Button variant="ghost" size="sm" onClick={() => void loadNext()}>
              Couldn’t load more. Try again
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

export function SpacerNode() {
  return <div className="flex-1" aria-hidden="true" />;
}

export function DividerNode() {
  return <Separator />;
}

/** A card that needs somebody has an edge. */
const CARD_EDGE = {
  neutral: '',
  info: 'border-[1.5px] border-info',
  positive: 'border-[1.5px] border-success',
  warning: 'border-[1.5px] border-warning',
  danger: 'border-[1.5px] border-destructive',
} as const;

export function CardNode({ node }: { node: ComponentOf<'card'> }) {
  const [run, busy] = useAction();
  const body = (
    <InBox.Provider value={true}>
      <CardContent className="flex flex-col gap-4 px-4">
        <BuiChildren nodes={node.children} />
      </CardContent>
    </InBox.Provider>
  );
  const edge = CARD_EDGE[enumOr(node.tone, TONES, 'neutral')];
  if (!isObject(node.action)) return <Card className={cn('py-4', edge)}>{body}</Card>;
  const action = node.action;
  return (
    <Card
      role="button"
      tabIndex={0}
      aria-disabled={busy}
      className={cn(
        'cursor-pointer py-4 focus-ring transition-colors hover:bg-[color-mix(in_srgb,var(--card),var(--foreground)_6%)]',
        edge,
      )}
      onClick={() => void run(action)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault();
          void run(action);
        }
      }}
    >
      {body}
    </Card>
  );
}
