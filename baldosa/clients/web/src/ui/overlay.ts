/**
 * Overlays: toast (shadcn/ui `Sonner`), dialog (`Dialog`) and sheet (`Sheet` / `Drawer`).
 *
 * - `.toast` with a tone (`.toast-info`, `.toast-success`, `.toast-warning`, `.toast-destructive`)
 *   colouring its leading `.icon`.
 * - `dialog.dialog` with `.dialog-header`, `.dialog-title`, `.dialog-description` and
 *   `.dialog-footer`; the native `::backdrop` is the overlay.
 * - `.sheet` + `.sheet-right` (edge-attached side panel) or `.sheet-bottom` (a drawer with a
 *   `.sheet-handle`), or `.sheet-full`.
 */
import { css } from 'lit';

export const toast = css`
  .toast {
    --toast-tone: var(--muted-foreground);
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
    width: 100%;
    padding: calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--popover);
    color: var(--popover-foreground);
    font-size: var(--text-sm);
    font-weight: 500;
    box-shadow: var(--shadow-lg);
    overflow-wrap: anywhere;
    animation: ui-slide-up var(--duration-slow) var(--ease-out);
  }
  .toast > .icon {
    color: var(--toast-tone);
  }
  .toast-info {
    --toast-tone: var(--info);
  }
  .toast-success {
    --toast-tone: var(--success);
  }
  .toast-warning {
    --toast-tone: var(--warning);
  }
  .toast-destructive {
    --toast-tone: var(--destructive);
  }
`;

export const dialog = css`
  dialog.dialog {
    display: none;
    width: min(32rem, calc(100vw - 2rem));
    max-height: calc(100dvh - 2rem);
    overflow-y: auto;
    margin: auto;
    padding: calc(var(--spacing) * 6);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--background);
    color: var(--foreground);
    box-shadow: var(--shadow-lg);
  }
  dialog.dialog[open] {
    display: grid;
    gap: calc(var(--spacing) * 4);
    animation: ui-zoom-in var(--duration-slow) var(--ease-out);
  }
  dialog.dialog::backdrop {
    background: var(--overlay);
    animation: ui-fade-in var(--duration-slow) var(--ease-out);
  }
  .dialog-header {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
  }
  .dialog-title {
    margin: 0;
    font: 600 var(--text-lg) / 1 var(--font-sans);
  }
  .dialog-description {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
    overflow-wrap: anywhere;
  }
  .dialog-footer {
    display: flex;
    flex-direction: column-reverse;
    gap: calc(var(--spacing) * 2);
  }
  @media (min-width: 640px) {
    .dialog-footer {
      flex-direction: row;
      justify-content: flex-end;
    }
  }
`;

export const sheet = css`
  .sheet {
    display: flex;
    flex-direction: column;
    background: var(--background);
    color: var(--foreground);
    box-shadow: var(--shadow-lg);
  }
  .sheet-right {
    border-inline-start: 1px solid var(--border);
    animation: ui-slide-in-right var(--duration-slow) var(--ease-out);
  }
  .sheet-bottom {
    border-top: 1px solid var(--border);
    border-radius: var(--radius-xl) var(--radius-xl) 0 0;
    animation: ui-slide-in-bottom var(--duration-slow) var(--ease-out);
  }
  .sheet-full {
    animation: ui-fade-in var(--duration-slow) var(--ease-out);
  }
  .sheet-handle {
    flex: none;
    align-self: center;
    width: calc(var(--spacing) * 24);
    height: calc(var(--spacing) * 6);
    padding: 0;
    border: 0;
    background: none;
    cursor: ns-resize;
    touch-action: none;
  }
  .sheet-handle::before {
    content: '';
    display: block;
    width: 100%;
    height: calc(var(--spacing) * 1.5);
    margin: calc(var(--spacing) * 3) 0 0;
    border-radius: var(--radius-full);
    background: var(--muted);
  }
`;
