/**
 * Badge (shadcn/ui `Badge`): `<span class=${badgeVariants({ variant })}>`.
 *
 * shadcn's `default`, `secondary`, `destructive`, `outline`, plus soft Baldosa tones `info`,
 * `success` and `warning`.
 */
import { css } from 'lit';
import { variants } from './cn';

export const badgeVariants = variants({
  base: 'badge',
  variants: {
    variant: {
      default: 'badge-default',
      secondary: 'badge-secondary',
      destructive: 'badge-destructive',
      outline: 'badge-outline',
      info: 'badge-info',
      success: 'badge-success',
      warning: 'badge-warning',
    },
  },
  defaults: { variant: 'default' },
});

export const badge = css`
  .badge {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: calc(var(--spacing) * 1);
    width: fit-content;
    flex: none;
    padding: calc(var(--spacing) * 0.5) calc(var(--spacing) * 2);
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    font: 500 var(--text-xs) / 1.33 var(--font-sans);
    white-space: nowrap;
    overflow: hidden;
  }
  .badge .icon {
    width: 0.75rem;
    height: 0.75rem;
  }
  .badge-default {
    background: var(--primary);
    color: var(--primary-foreground);
  }
  .badge-secondary {
    background: var(--secondary);
    color: var(--secondary-foreground);
  }
  .badge-destructive {
    background: var(--destructive);
    color: var(--destructive-foreground);
  }
  .badge-outline {
    border-color: var(--border);
    color: var(--foreground);
  }
  .badge-info,
  .badge-success,
  .badge-warning {
    --badge-tone: var(--info);
    border-color: color-mix(in oklab, var(--badge-tone) 25%, transparent);
    background: color-mix(in oklab, var(--badge-tone) 10%, transparent);
    color: var(--badge-tone);
  }
  .badge-success {
    --badge-tone: var(--success);
  }
  .badge-warning {
    --badge-tone: var(--warning);
  }
`;
