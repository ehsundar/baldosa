/** Typed values (§11), coins, avatars and swatches, shared by several components. */
import { Avatar, AvatarFallback, AvatarImage } from '../components/ui/avatar';
import { cn } from '../lib/utils';
import {
  formatCoins,
  formatDateTime,
  formatNumber,
  initials,
  safeColour,
} from '../protocol/format';
import { safeMediaUrl } from '../protocol/media';
import { enumOr, isObject, num, str, type Theme } from '../protocol/types';

export function Coins({
  amount,
  theme,
  signed,
}: {
  amount: number;
  theme: Theme;
  signed: boolean;
}) {
  const f = formatCoins(amount, theme.coin, signed);
  return (
    <span className="tabular-nums">
      <span aria-hidden="true">{f.text}</span>
      <span className="sr-only">{f.label}</span>
    </span>
  );
}

export function Swatch({ colour, className }: { colour: string; className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={cn('inline-block size-4 shrink-0 rounded-sm border', className)}
      style={{ backgroundColor: colour }}
    />
  );
}

/** A typed value formatted natively; unknown kinds show their `value` as text when it is one. */
export function DisplayValue({
  value,
  theme,
  signedCoins = false,
}: {
  value: unknown;
  theme: Theme;
  signedCoins?: boolean;
}) {
  if (!isObject(value)) return null;
  switch (value.type) {
    case 'text':
      return <>{str(value.value)}</>;
    case 'number':
      return <span className="tabular-nums">{formatNumber(num(value.value))}</span>;
    case 'coins':
      return <Coins amount={num(value.value)} theme={theme} signed={signedCoins} />;
    case 'datetime': {
      const style = enumOr(
        value.style,
        ['date', 'date_time', 'relative', 'time'] as const,
        'date_time',
      );
      return <time dateTime={str(value.value)}>{formatDateTime(str(value.value), style)}</time>;
    }
    case 'colour': {
      const c = safeColour(value.value);
      return c ? (
        <span className="inline-flex items-center gap-2 font-mono">
          <Swatch colour={c} />
          {c}
        </span>
      ) : null;
    }
    default:
      return typeof value.value === 'string' ? <>{value.value}</> : null;
  }
}

const AVATAR_SIZE = {
  small: 'size-8 text-[0.8125rem]',
  medium: 'size-11 text-lg',
  large: 'size-15 text-2xl',
} as const;

/** A picture or initials; the name is the accessible label. */
export function BuiAvatar({
  name,
  url,
  size,
}: {
  name: string;
  url: unknown;
  size: keyof typeof AVATAR_SIZE;
}) {
  const src = safeMediaUrl(url);
  return (
    <Avatar role="img" aria-label={name} className={AVATAR_SIZE[size]}>
      {src && <AvatarImage src={src} alt="" loading="lazy" />}
      <AvatarFallback aria-hidden="true">{initials(name)}</AvatarFallback>
    </Avatar>
  );
}
