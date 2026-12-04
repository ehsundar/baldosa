/**
 * Field (shadcn/ui `Label`, `Input`, `Textarea`, `Select` and `Field`): `.field` holds a `.label`,
 * a control with class `.input` (on `<input>`, `<textarea>` or `<select>`), an optional
 * `.field-description` and a `.field-error`. `aria-invalid="true"` turns the control red.
 */
import { css } from 'lit';

export const field = css`
  .field {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
    min-width: 0;
    margin: 0;
    padding: 0;
    border: 0;
  }
  .label,
  .field > legend {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
    padding: 0;
    font: 500 var(--text-sm) / 1 var(--font-sans);
    user-select: none;
  }
  .field > legend {
    margin-bottom: calc(var(--spacing) * 2);
  }
  .required {
    color: var(--destructive);
  }
  .input {
    width: 100%;
    min-width: 0;
    min-height: var(--control);
    padding: calc(var(--spacing) * 1) calc(var(--spacing) * 3);
    border: 1px solid var(--input);
    border-radius: var(--radius-md);
    background: transparent;
    color: inherit;
    /* 16 px on phones so iOS does not zoom into the field. */
    font: var(--text-base) / 1.5 var(--font-sans);
    box-shadow: var(--shadow-xs);
    outline: none;
    transition:
      border-color var(--duration-fast),
      box-shadow var(--duration-fast);
  }
  @media (min-width: 768px) {
    .input {
      font-size: var(--text-sm);
    }
  }
  .input::placeholder {
    color: var(--muted-foreground);
  }
  .input:focus-visible {
    outline: none;
    border-color: var(--ring);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 50%, transparent);
  }
  .input[aria-invalid='true'] {
    border-color: var(--destructive);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--destructive) 20%, transparent);
  }
  .input:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  textarea.input {
    min-height: calc(var(--spacing) * 16);
    padding-block: calc(var(--spacing) * 2);
    resize: vertical;
  }
  select.input {
    appearance: none;
    padding-inline-end: calc(var(--spacing) * 9);
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16' fill='none' stroke='%23737373' stroke-width='2' stroke-linecap='round' stroke-linejoin='round' viewBox='0 0 24 24'%3E%3Cpath d='m6 9 6 6 6-6'/%3E%3C/svg%3E");
    background-repeat: no-repeat;
    background-position: right calc(var(--spacing) * 3) center;
  }
  fieldset:disabled {
    opacity: 0.5;
  }
  .field-description {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
  .field-error {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--destructive);
  }
  input[type='range'] {
    accent-color: var(--primary);
  }
  @media (prefers-color-scheme: dark) {
    .input {
      background-color: color-mix(in oklab, var(--input) 30%, transparent);
    }
    .input[aria-invalid='true'] {
      box-shadow: 0 0 0 3px color-mix(in oklab, var(--destructive) 40%, transparent);
    }
  }
`;
