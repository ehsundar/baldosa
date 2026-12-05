/**
 * Dock: the floating tab bar over the wall (in the spirit of shadcn/ui `Tabs`, as a bottom
 * navigation bar). `.dock` holds `.dock-item` buttons (icon over label); the current one has
 * `aria-current="page"`. `.dock-avatar` is a member's initials in the brand colour.
 */
import { css } from 'lit';

export const dock = css`
  .dock {
    display: inline-flex;
    align-items: stretch;
    gap: calc(var(--spacing) * 1);
    padding: calc(var(--spacing) * 1);
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: color-mix(in oklab, var(--background) 85%, transparent);
    -webkit-backdrop-filter: blur(12px);
    backdrop-filter: blur(12px);
    box-shadow: var(--shadow-lg);
  }
  .dock-item {
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: calc(var(--spacing) * 1);
    min-width: calc(var(--spacing) * 16);
    min-height: calc(var(--spacing) * 12);
    padding: calc(var(--spacing) * 1) calc(var(--spacing) * 3);
    border: 0;
    border-radius: var(--radius-lg);
    background: none;
    color: var(--muted-foreground);
    font: 500 var(--text-xs) / 1 var(--font-sans);
    cursor: pointer;
    transition:
      color var(--duration-fast),
      background-color var(--duration-fast);
  }
  .dock-item .icon {
    width: 1.25rem;
    height: 1.25rem;
  }
  .dock-item:hover {
    color: var(--foreground);
    background: color-mix(in oklab, var(--accent) 60%, transparent);
  }
  .dock-item[aria-current='page'] {
    color: var(--accent-foreground);
    background: var(--accent);
  }
  .dock-avatar {
    display: inline-grid;
    place-items: center;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: 50%;
    background: var(--brand);
    color: var(--brand-foreground);
    font: 600 0.625rem / 1 var(--font-sans);
  }
  @media (max-width: 380px) {
    .dock-item {
      min-width: calc(var(--spacing) * 14);
      padding-inline: calc(var(--spacing) * 2);
    }
  }
`;
