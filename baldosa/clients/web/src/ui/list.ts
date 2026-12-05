/**
 * List and item (shadcn/ui `Item` in an outlined group): `ul.list > li > .row`. A row has an
 * optional `.leading` (`.icon-box`, `.thumb`, an avatar or a swatch), `.row-text` with `.row-title`
 * and `.row-subtitle`, an optional `.trailing`, and `.row-mark` (chevron) when it navigates.
 * `.row.interactive` rows are buttons.
 */
import { css } from 'lit';

export const list = css`
  .list {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--card);
    overflow: hidden;
  }
  .list > li + li {
    border-top: 1px solid var(--border);
  }
  .row {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 3);
    width: 100%;
    min-height: calc(var(--control) + var(--spacing) * 4);
    padding: calc(var(--spacing) * 2.5) calc(var(--spacing) * 4);
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    font-size: var(--text-sm);
    text-align: start;
  }
  .row-text {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 0.5);
  }
  .row-title {
    font-weight: 500;
    line-height: 1.25;
  }
  .row-subtitle {
    color: var(--muted-foreground);
    line-height: 1.4;
  }
  .trailing {
    flex: 0 1 auto;
    color: var(--muted-foreground);
    text-align: end;
    font-variant-numeric: tabular-nums;
  }
  .row-mark {
    display: inline-flex;
    color: var(--muted-foreground);
  }
  .interactive {
    cursor: pointer;
    transition: background-color var(--duration-fast);
  }
  .row.interactive:hover {
    background: color-mix(in oklab, var(--accent) 50%, transparent);
  }
  .row.interactive:focus-visible {
    outline-offset: -3px;
  }
  .leading.icon-box {
    display: inline-grid;
    place-items: center;
    flex: none;
    width: calc(var(--spacing) * 8);
    height: calc(var(--spacing) * 8);
    /* Centred in a thumbnail-wide slot, so titles line up whatever leads the row. */
    margin-inline: calc((var(--spacing) * 10 - var(--spacing) * 8) / 2);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--muted);
    color: var(--foreground);
  }
  .thumb {
    flex: none;
    width: calc(var(--spacing) * 10);
    height: calc(var(--spacing) * 10);
    border-radius: var(--radius-sm);
    background: var(--muted);
    object-fit: cover;
  }
  .row-skeleton {
    padding: calc(var(--spacing) * 4);
  }
  .row-skeleton .skeleton {
    height: 1rem;
    width: 60%;
  }
`;
