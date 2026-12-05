/**
 * Alert (shadcn/ui `Alert`): `.alert` with a leading `.icon`, an `.alert-body` holding
 * `.alert-title` and `.alert-description`, and an optional action. Tones: `.alert-info`,
 * `.alert-success`, `.alert-warning`, `.alert-destructive` (neutral by default).
 */
import { css } from 'lit';

export const alert = css`
  .alert {
    --alert-tone: var(--card-foreground);
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: calc(var(--spacing) * 2) calc(var(--spacing) * 3);
    width: 100%;
    padding: calc(var(--spacing) * 3) calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--card);
    color: var(--card-foreground);
    font-size: var(--text-sm);
  }
  .alert > .icon {
    margin-top: 0.125rem;
    color: var(--alert-tone);
  }
  .alert-body {
    flex: 1 1 12rem;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 0.5);
  }
  .alert-title {
    font-weight: 500;
    letter-spacing: -0.01em;
    color: var(--alert-tone);
  }
  .alert-description {
    color: var(--muted-foreground);
    line-height: 1.6;
  }
  .alert-body:not(:has(.alert-title)) .alert-description {
    color: inherit;
  }
  .alert-info {
    --alert-tone: var(--info);
  }
  .alert-success {
    --alert-tone: var(--success);
  }
  .alert-warning {
    --alert-tone: var(--warning);
    border-color: color-mix(in oklab, var(--warning) 30%, var(--border));
  }
  .alert-destructive {
    --alert-tone: var(--destructive);
    border-color: color-mix(in oklab, var(--destructive) 30%, var(--border));
  }
  .alert-destructive .alert-description {
    color: color-mix(in oklab, var(--destructive) 90%, transparent);
  }
`;
