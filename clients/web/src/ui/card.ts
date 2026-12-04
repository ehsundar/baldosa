/**
 * Card (shadcn/ui `Card`): `.card` with optional `.card-header`, `.card-title`, `.card-description`,
 * `.card-content` and `.card-footer`. `.card.interactive` is a card that is one button.
 */
import { css } from 'lit';

export const card = css`
  .card {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 3);
    padding: calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--card);
    color: var(--card-foreground);
    box-shadow: var(--shadow-xs);
  }
  .card-header {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 1.5);
  }
  .card-title {
    margin: 0;
    font: 600 var(--text-base) / 1 var(--font-sans);
  }
  .card-description {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
  .card-content {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
  }
  .card-footer {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
  }
  .card.interactive {
    cursor: pointer;
    transition:
      background-color var(--duration-fast),
      border-color var(--duration-fast);
  }
  .card.interactive:hover {
    background: color-mix(in oklab, var(--accent) 50%, var(--card));
  }
`;
