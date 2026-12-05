/**
 * Choice and switch (shadcn/ui `RadioGroup` as choice cards, `Tabs` list as a segmented control,
 * and `Switch`), styled on native inputs so forms keep working.
 *
 * - `.choice .options > label.option`: one card per option with a radio, its label and an
 *   `.option-detail` (e.g. the price) at the end; the checked card takes a primary border.
 * - `.choice.segmented`: the options as a shadcn tabs list.
 * - `input.switch[role='switch']`: a switch.
 */
import { css } from 'lit';

export const choice = css`
  .choice .options {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
  }
  .option {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 3);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }
  .option-detail {
    margin-inline-start: auto;
    color: var(--muted-foreground);
    font-weight: 400;
    text-align: end;
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }

  /* Choice cards. */
  .choice:not(.segmented) .option {
    min-height: var(--control-lg);
    padding: calc(var(--spacing) * 3) calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    transition:
      background-color var(--duration-fast),
      border-color var(--duration-fast);
  }
  .choice:not(.segmented) .option:hover {
    background: color-mix(in oklab, var(--accent) 50%, transparent);
  }
  .choice:not(.segmented) .option:has(input:checked) {
    border-color: var(--primary);
    background: color-mix(in oklab, var(--primary) 5%, transparent);
  }
  .choice:not(.segmented) .option:has(input:checked) .option-detail {
    color: var(--foreground);
    font-weight: 500;
  }
  .choice:not(.segmented) .option:has(input:focus-visible) {
    border-color: var(--ring);
    box-shadow: 0 0 0 3px color-mix(in oklab, var(--ring) 50%, transparent);
  }
  .choice:not(.segmented) input[type='radio'] {
    appearance: none;
    display: grid;
    place-items: center;
    flex: none;
    width: 1rem;
    height: 1rem;
    margin: 0;
    border: 1px solid var(--input);
    border-radius: 50%;
    box-shadow: var(--shadow-xs);
    outline: none;
  }
  .choice:not(.segmented) input[type='radio']:checked {
    border-color: var(--primary);
  }
  .choice:not(.segmented) input[type='radio']:checked::after {
    content: '';
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: var(--primary);
  }

  /* Segmented: a shadcn tabs list. */
  .choice.segmented .options {
    flex-direction: row;
    gap: 0;
    min-height: var(--control);
    padding: 3px;
    border-radius: var(--radius-lg);
    background: var(--muted);
    color: var(--muted-foreground);
  }
  .choice.segmented .option {
    flex: 1;
    justify-content: center;
    padding: calc(var(--spacing) * 1) calc(var(--spacing) * 2);
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    color: var(--foreground);
    transition:
      background-color var(--duration-fast),
      box-shadow var(--duration-fast);
  }
  .choice.segmented .option:has(input:checked) {
    background: var(--background);
    box-shadow: var(--shadow-sm);
  }
  .choice.segmented .option:has(input:focus-visible) {
    outline: 3px solid color-mix(in oklab, var(--ring) 50%, transparent);
  }
  .choice.segmented input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  @media (prefers-color-scheme: dark) {
    .choice:not(.segmented) .option:has(input:checked) {
      background: color-mix(in oklab, var(--primary) 10%, transparent);
    }
    .choice:not(.segmented) input[type='radio'] {
      background: color-mix(in oklab, var(--input) 30%, transparent);
    }
    .choice.segmented .option {
      color: var(--muted-foreground);
    }
    .choice.segmented .option:has(input:checked) {
      border-color: var(--input);
      background: color-mix(in oklab, var(--input) 30%, transparent);
      color: var(--foreground);
    }
  }

  /* Switch. */
  .toggle {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: calc(var(--spacing) * 4);
  }
  input.switch {
    appearance: none;
    position: relative;
    flex: none;
    width: 2rem;
    height: 1.15rem;
    margin: 0;
    border: 1px solid transparent;
    border-radius: var(--radius-full);
    background: var(--input);
    box-shadow: var(--shadow-xs);
    cursor: pointer;
    transition: background-color var(--duration-fast);
  }
  input.switch::after {
    content: '';
    position: absolute;
    top: 50%;
    left: 0;
    width: 1rem;
    height: 1rem;
    border-radius: 50%;
    background: var(--background);
    transform: translateY(-50%);
    transition: transform var(--duration-fast) var(--ease-out);
  }
  input.switch:checked {
    background: var(--primary);
  }
  input.switch:checked::after {
    transform: translate(calc(100% - 2px), -50%);
  }
  input.switch:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  @media (prefers-color-scheme: dark) {
    input.switch {
      background: color-mix(in oklab, var(--input) 80%, transparent);
    }
    input.switch::after {
      background: var(--foreground);
    }
    input.switch:checked::after {
      background: var(--primary-foreground);
    }
  }
  /* Touch: the switch itself grows towards the hit target. */
  @media (pointer: coarse) {
    input.switch {
      width: 2.75rem;
      height: 1.5rem;
    }
    input.switch::after {
      width: 1.375rem;
      height: 1.375rem;
    }
  }
`;
