/**
 * Button (shadcn/ui `Button`): `<button class=${buttonVariants({ variant, size })}>`.
 *
 * Variants: `default` (primary action), `secondary`, `outline`, `ghost`, `destructive`, `link`.
 * Sizes: `default`, `sm`, `lg`, `icon`. A leading `.icon` or `.spinner` sits before the label.
 */
import { css } from 'lit';
import { variants } from './cn';

export const buttonVariants = variants({
  base: 'btn',
  variants: {
    variant: {
      default: 'btn-default',
      secondary: 'btn-secondary',
      outline: 'btn-outline',
      ghost: 'btn-ghost',
      destructive: 'btn-destructive',
      link: 'btn-link',
    },
    size: {
      default: 'btn-md',
      sm: 'btn-sm',
      lg: 'btn-lg',
      icon: 'btn-icon',
    },
  },
  defaults: { variant: 'default', size: 'default' },
});

export const button = css`
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: calc(var(--spacing) * 2);
    flex: none;
    max-width: 100%;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: none;
    color: inherit;
    font: 500 var(--text-sm) / 1.25 var(--font-sans);
    text-align: center;
    cursor: pointer;
    user-select: none;
    transition:
      background-color var(--duration-fast),
      color var(--duration-fast),
      border-color var(--duration-fast),
      box-shadow var(--duration-fast);
  }
  .btn:disabled {
    opacity: 0.5;
    pointer-events: none;
  }
  .btn[aria-invalid='true'] {
    border-color: var(--destructive);
  }

  /* Sizes. */
  .btn-md {
    min-height: var(--control);
    padding: calc(var(--spacing) * 2) calc(var(--spacing) * 4);
  }
  .btn-md:has(> .icon:first-child) {
    padding-inline-start: calc(var(--spacing) * 3);
  }
  .btn-sm {
    min-height: var(--control-sm);
    gap: calc(var(--spacing) * 1.5);
    padding: calc(var(--spacing) * 1) calc(var(--spacing) * 3);
  }
  .btn-lg {
    min-height: var(--control-lg);
    padding: calc(var(--spacing) * 2) calc(var(--spacing) * 6);
  }
  .btn-icon {
    width: var(--control);
    min-width: var(--control);
    height: var(--control);
    padding: 0;
  }

  /* Variants. */
  .btn-default {
    background: var(--primary);
    color: var(--primary-foreground);
    box-shadow: var(--shadow-xs);
  }
  .btn-default:hover {
    background: color-mix(in oklab, var(--primary) 90%, transparent);
  }
  .btn-secondary {
    background: var(--secondary);
    color: var(--secondary-foreground);
    box-shadow: var(--shadow-xs);
  }
  .btn-secondary:hover {
    background: color-mix(in oklab, var(--secondary) 80%, transparent);
  }
  .btn-outline {
    border-color: var(--border);
    background: var(--background);
    color: var(--foreground);
    box-shadow: var(--shadow-xs);
  }
  .btn-outline:hover {
    background: var(--accent);
    color: var(--accent-foreground);
  }
  .btn-ghost:hover {
    background: var(--accent);
    color: var(--accent-foreground);
  }
  .btn-destructive {
    background: var(--destructive);
    color: var(--destructive-foreground);
    box-shadow: var(--shadow-xs);
  }
  .btn-destructive:hover {
    background: color-mix(in oklab, var(--destructive) 90%, transparent);
  }
  .btn-destructive:focus-visible {
    outline-color: color-mix(in oklab, var(--destructive) 20%, transparent);
  }
  .btn-link {
    color: var(--primary);
    text-underline-offset: 4px;
  }
  .btn-link:hover {
    text-decoration: underline;
  }
  @media (prefers-color-scheme: dark) {
    .btn-outline {
      border-color: var(--input);
      background: color-mix(in oklab, var(--input) 30%, transparent);
    }
    .btn-outline:hover {
      background: color-mix(in oklab, var(--input) 50%, transparent);
    }
    .btn-ghost:hover {
      background: color-mix(in oklab, var(--accent) 50%, transparent);
    }
    .btn-destructive {
      background: color-mix(in oklab, var(--destructive) 60%, transparent);
    }
  }
`;
