/**
 * Baldosa UI: base rules every shadow root adopts — the focus ring, icon sizing, `.sr-only`,
 * the shared keyframes and reduced motion.
 */
import { css } from 'lit';

export const base = css`
  *,
  *::before,
  *::after {
    box-sizing: border-box;
  }
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  /* shadcn's focus ring: 3px of the ring colour at half strength. */
  :focus-visible {
    outline: 3px solid color-mix(in oklab, var(--ring) 50%, transparent);
    outline-offset: 0;
  }
  .icon {
    flex: none;
    width: 1rem;
    height: 1rem;
  }
  .text-muted {
    color: var(--muted-foreground);
  }
  @keyframes ui-fade-in {
    from {
      opacity: 0;
    }
  }
  @keyframes ui-zoom-in {
    from {
      opacity: 0;
      transform: scale(0.95);
    }
  }
  @keyframes ui-slide-in-bottom {
    from {
      transform: translateY(100%);
    }
  }
  @keyframes ui-slide-in-right {
    from {
      transform: translateX(100%);
    }
  }
  @keyframes ui-slide-up {
    from {
      opacity: 0;
      transform: translateY(calc(var(--spacing) * 4));
    }
  }
  @keyframes ui-spin {
    to {
      transform: rotate(360deg);
    }
  }
  @keyframes ui-pulse {
    50% {
      opacity: 0.5;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    * {
      animation: none !important;
      transition: none !important;
    }
  }
`;
