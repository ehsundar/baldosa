/**
 * Display components: separator, skeleton, spinner, progress (shadcn/ui `Separator`, `Skeleton`,
 * `Spinner`, `Progress`) and media — avatar, swatch, image (shadcn/ui `Avatar`, `AspectRatio`).
 */
import { css } from 'lit';

export const feedback = css`
  .separator {
    flex: none;
    width: 100%;
    height: 1px;
    margin: 0;
    border: 0;
    background: var(--border);
  }
  .skeleton {
    display: block;
    border-radius: var(--radius-md);
    background: var(--accent);
    animation: ui-pulse 2s var(--ease-in-out) infinite;
  }
  .spinner {
    flex: none;
    width: 1rem;
    height: 1rem;
    border: 2px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: ui-spin 0.75s linear infinite;
  }
  /* Indeterminate progress: a thin bar in the brand colour. */
  .progress-bar {
    height: 2px;
    overflow: hidden;
    background: color-mix(in oklab, var(--brand) 20%, transparent);
  }
  .progress-bar::after {
    content: '';
    display: block;
    width: 40%;
    height: 100%;
    background: var(--brand);
    animation: ui-progress 1.1s var(--ease-in-out) infinite;
  }
  @keyframes ui-progress {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(250%);
    }
  }
`;

export const media = css`
  .avatar {
    display: inline-grid;
    place-items: center;
    flex: none;
    overflow: hidden;
    border-radius: 50%;
    background: var(--muted);
    color: var(--foreground);
    font: 500 var(--text-sm) / 1 var(--font-sans);
  }
  .avatar.small {
    width: calc(var(--spacing) * 8);
    height: calc(var(--spacing) * 8);
    font-size: var(--text-xs);
  }
  .avatar.medium {
    width: calc(var(--spacing) * 10);
    height: calc(var(--spacing) * 10);
  }
  .avatar.large {
    width: calc(var(--spacing) * 16);
    height: calc(var(--spacing) * 16);
    font-size: var(--text-xl);
  }
  .avatar img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .swatch {
    display: inline-block;
    flex: none;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: var(--radius-sm);
    box-shadow: 0 0 0 1px var(--border) inset;
    vertical-align: middle;
  }
  /* A colour leading a row: the same size as a picture thumbnail, so rows line up. */
  .leading .swatch {
    width: calc(var(--spacing) * 10);
    height: calc(var(--spacing) * 10);
  }
  .image {
    position: relative;
    width: 100%;
    overflow: hidden;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--muted);
  }
  .image img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
`;
