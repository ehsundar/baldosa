/**
 * Baldosa design system: components (docs/15-design-system.md §3).
 *
 * Each component is one CSS block built only from tokens (`tokens.ts`). Shadow roots adopt the ones
 * they use (`designSystem` adopts them all); markup applies them by class. Screens and shell parts do
 * not restyle components: a new look is a new variant here.
 *
 * | Component | Classes |
 * |---|---|
 * | surface | `.glass` (floating panel), `.glass.strong` (dialogs), `.fill` (inner surface) |
 * | button | `.btn` + `.primary` / `.destructive` / `.plain`, `.icon-btn`, `.chip` (glass pill over the wall) |
 * | tab bar | `.tab-bar` (floating liquid-glass island), `.tab` + `aria-current="page"`, `.tab-avatar` |
 * | field | `.field`, text inputs, `textarea`, `select`, `.help`, `.field-error`, `.required` |
 * | choice | `.choice` (selectable rows), `.choice.segmented` (pill switcher) |
 * | switch | `input[role='switch']` |
 * | list | `.list`, `.row`, `.interactive`, `.divider` |
 * | feedback | `.badge`, `.banner`, `.toast`, `.spinner`, `.skeleton`, `.progress-bar` |
 * | dialog | `dialog.dialog` |
 * | media | `.avatar`, `.thumb`, `.swatch`, `.image` |
 * | base | `.sr-only`, `:focus-visible`, reduced motion |
 */
import { css } from 'lit';
import { tokens } from './tokens';

export const base = css`
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  :focus-visible {
    outline: 2px solid var(--ds-accent);
    outline-offset: 2px;
  }
  @media (prefers-reduced-motion: reduce) {
    * {
      animation: none !important;
      transition: none !important;
    }
  }
`;

export const surface = css`
  .glass {
    background: var(--ds-glass);
    -webkit-backdrop-filter: var(--ds-glass-blur);
    backdrop-filter: var(--ds-glass-blur);
    border-radius: var(--ds-radius-lg);
    box-shadow:
      0 0 0 1px var(--ds-glass-edge) inset,
      var(--ds-elevation-3);
  }
  .glass.strong {
    background: var(--ds-glass-strong);
  }
  .fill {
    background: var(--ds-fill);
    border-radius: var(--ds-radius-md);
  }
  @keyframes ds-rise {
    from {
      opacity: 0;
      transform: translateY(1.5rem) scale(0.98);
    }
  }
  @keyframes ds-pop {
    from {
      opacity: 0;
      transform: translateY(0.75rem) scale(0.96);
    }
  }
`;

export const button = css`
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--ds-space-2);
    min-height: var(--ds-control);
    max-width: 100%;
    box-sizing: border-box;
    padding: var(--ds-space-2) var(--ds-space-5);
    border: 0;
    border-radius: var(--ds-radius-pill);
    font: 600 var(--ds-text-md) / 1.2 var(--ds-font-display);
    text-align: center;
    cursor: pointer;
    background: var(--ds-fill-strong);
    color: var(--ds-fg);
    transition:
      transform var(--ds-fast),
      filter var(--ds-fast);
  }
  .btn:hover:not(:disabled) {
    filter: brightness(1.06);
  }
  .btn:active:not(:disabled) {
    transform: scale(0.98);
  }
  .btn.primary {
    background: var(--ds-accent);
    color: var(--ds-on-accent);
    box-shadow:
      0 1px 0 rgb(255 255 255 / 25%) inset,
      0 8px 24px -6px color-mix(in srgb, var(--ds-accent) 70%, transparent);
  }
  .btn.destructive {
    background: color-mix(in srgb, var(--ds-danger) 16%, transparent);
    color: var(--ds-danger);
  }
  .btn.plain {
    background: none;
    color: var(--ds-accent);
  }
  .btn:disabled,
  .icon-btn:disabled {
    opacity: 0.5;
    cursor: not-allowed;
  }
  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    min-width: var(--ds-hit);
    min-height: var(--ds-hit);
    padding: 0 var(--ds-space-2);
    border: 0;
    border-radius: var(--ds-radius-pill);
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
    transition: background-color var(--ds-fast);
  }
  .icon-btn:hover:not(:disabled) {
    background: var(--ds-fill);
  }
  .icon-btn:active:not(:disabled) {
    background: var(--ds-fill-strong);
  }
  /* A glass pill floating over the wall (top-level shell controls). Always on a dark wall. */
  .chip {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--ds-space-2);
    min-height: var(--ds-hit);
    min-width: var(--ds-hit);
    box-sizing: border-box;
    padding: 0 var(--ds-space-4);
    border: 0;
    border-radius: var(--ds-radius-pill);
    background: color-mix(in srgb, var(--ds-grout) 60%, transparent);
    -webkit-backdrop-filter: blur(20px) saturate(1.8);
    backdrop-filter: blur(20px) saturate(1.8);
    color: #eceef2;
    font: 600 var(--ds-text-md) / 1 var(--ds-font-display);
    cursor: pointer;
    box-shadow:
      0 0 0 1px rgb(255 255 255 / 14%) inset,
      var(--ds-elevation-2);
    transition: transform var(--ds-fast);
  }
  .chip:active {
    transform: scale(0.95);
  }
  .chip.accent {
    padding: 0;
    background: var(--ds-brand-accent, var(--ds-cobalt));
    color: #fff;
    box-shadow:
      0 0 0 2px rgb(255 255 255 / 35%),
      var(--ds-elevation-2);
  }
  .chip:focus-visible {
    outline: 2px solid #fff;
  }
`;

/*
 * The floating tab bar: a liquid-glass island at the bottom of the screen, over the wall (so always
 * dark glass). Layers: a deep blur with raised saturation (the wall's colours bleed through), a top
 * specular highlight, a soft inner rim, and a lighter glass lens behind the current tab.
 */
export const tabBar = css`
  .tab-bar {
    position: relative;
    display: inline-flex;
    align-items: stretch;
    gap: 2px;
    padding: 5px;
    border-radius: var(--ds-radius-pill);
    background:
      linear-gradient(180deg, rgb(255 255 255 / 16%), rgb(255 255 255 / 3%) 55%),
      color-mix(in srgb, var(--ds-grout) 42%, transparent);
    -webkit-backdrop-filter: blur(22px) saturate(2.2) brightness(1.08);
    backdrop-filter: blur(22px) saturate(2.2) brightness(1.08);
    box-shadow:
      inset 0 1px 0 rgb(255 255 255 / 38%),
      inset 0 -1px 0 rgb(255 255 255 / 8%),
      inset 0 0 0 1px rgb(255 255 255 / 12%),
      0 18px 44px -12px rgb(0 0 0 / 65%);
  }
  /* A faint refraction sheen across the top-left of the glass. */
  .tab-bar::before {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background: radial-gradient(120% 90% at 20% 0%, rgb(255 255 255 / 14%), transparent 55%);
    pointer-events: none;
  }
  .tab {
    position: relative;
    display: inline-flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    min-width: 4.5rem;
    min-height: 3.25rem;
    padding: var(--ds-space-1) var(--ds-space-3);
    border: 0;
    border-radius: var(--ds-radius-pill);
    background: none;
    color: rgb(236 238 242 / 72%);
    font: 600 0.6875rem / 1.1 var(--ds-font-display);
    letter-spacing: 0.01em;
    cursor: pointer;
    transition:
      color var(--ds-fast),
      background-color var(--ds-fast),
      transform var(--ds-fast) var(--ds-ease);
  }
  .tab .icon {
    width: 1.5rem;
    height: 1.5rem;
  }
  .tab:hover {
    color: #fff;
  }
  .tab:active {
    transform: scale(0.94);
  }
  .tab[aria-current='page'] {
    color: #fff;
    background: linear-gradient(180deg, rgb(255 255 255 / 24%), rgb(255 255 255 / 9%));
    box-shadow:
      inset 0 1px 0 rgb(255 255 255 / 42%),
      inset 0 0 0 1px rgb(255 255 255 / 10%),
      0 4px 12px -4px rgb(0 0 0 / 40%);
  }
  .tab[aria-current='page'] .icon {
    color: var(--ds-brand-accent-dark, #8fa8ff);
  }
  .tab:focus-visible {
    outline: 2px solid #fff;
    outline-offset: -2px;
  }
  .tab-avatar {
    display: inline-grid;
    place-items: center;
    width: 1.5rem;
    height: 1.5rem;
    border-radius: 50%;
    background: var(--ds-brand-accent, var(--ds-cobalt));
    color: #fff;
    font: 700 0.625rem / 1 var(--ds-font-display);
    box-shadow: 0 0 0 1.5px rgb(255 255 255 / 45%);
  }
  @media (max-width: 380px) {
    .tab {
      min-width: 3.75rem;
      padding-inline: var(--ds-space-2);
    }
  }
`;

export const field = css`
  .field {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-1);
    border: 0;
    padding: 0;
    margin: 0;
    min-width: 0;
  }
  .field > label,
  .field > legend {
    font-weight: 600;
    font-size: var(--ds-text-sm);
    color: var(--ds-fg-muted);
    padding: 0 0 0 var(--ds-space-1);
  }
  .required {
    color: var(--ds-danger);
  }
  input[type='text'],
  input[type='email'],
  input[type='url'],
  input[type='number'],
  textarea,
  select {
    font: inherit;
    color: inherit;
    min-width: 0;
    min-height: var(--ds-hit);
    box-sizing: border-box;
    padding: var(--ds-space-2) var(--ds-space-4);
    background: var(--ds-fill);
    border: 1px solid var(--ds-fill-strong);
    border-radius: var(--ds-radius);
    transition:
      border-color var(--ds-fast),
      background-color var(--ds-fast);
  }
  input[type='text']:focus,
  input[type='email']:focus,
  input[type='url']:focus,
  input[type='number']:focus,
  textarea:focus,
  select:focus {
    border-color: var(--ds-accent);
    background: var(--ds-fill-strong);
  }
  textarea {
    resize: vertical;
  }
  select {
    appearance: none;
    padding-inline-end: 2.25rem;
    background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='12' height='8' fill='none' stroke='%23888' stroke-width='1.75' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='m1 1.5 5 5 5-5'/%3E%3C/svg%3E");
    background-repeat: no-repeat;
    background-position: right var(--ds-space-4) center;
  }
  [aria-invalid='true'] {
    border-color: var(--ds-danger);
  }
  input:disabled,
  textarea:disabled,
  select:disabled,
  fieldset:disabled {
    opacity: 0.55;
  }
  .help {
    font-size: var(--ds-text-xs);
    color: var(--ds-fg-muted);
    padding-inline-start: var(--ds-space-1);
  }
  .field-error {
    font-size: var(--ds-text-xs);
    color: var(--ds-danger);
    padding-inline-start: var(--ds-space-1);
  }
`;

export const choice = css`
  .choice .options {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-2);
  }
  .option {
    display: flex;
    align-items: center;
    gap: var(--ds-space-3);
    font-weight: 500;
    cursor: pointer;
  }
  .option-detail {
    margin-inline-start: auto;
    white-space: nowrap;
    color: var(--ds-fg-muted);
    text-align: end;
    font-variant-numeric: tabular-nums;
  }
  /* Selectable rows. */
  .choice:not(.segmented) .option {
    padding: var(--ds-space-3) var(--ds-space-4);
    border-radius: var(--ds-radius);
    background: var(--ds-fill);
    box-shadow: 0 0 0 1px transparent inset;
    transition:
      background-color var(--ds-fast),
      box-shadow var(--ds-fast);
  }
  .choice:not(.segmented) .option:hover {
    background: var(--ds-fill-strong);
  }
  .choice:not(.segmented) .option:has(input:checked) {
    background: color-mix(in srgb, var(--ds-accent) 16%, transparent);
    box-shadow: 0 0 0 1.5px var(--ds-accent) inset;
  }
  .choice:not(.segmented) .option:has(input:checked) .option-detail {
    color: var(--ds-fg);
    font-weight: 600;
  }
  .choice:not(.segmented) input[type='radio'] {
    accent-color: var(--ds-accent);
    margin: 0;
    flex: none;
  }
  /* Segmented pill switcher. */
  .choice.segmented .options {
    flex-direction: row;
    gap: 0;
    padding: 3px;
    background: var(--ds-fill);
    border-radius: var(--ds-radius-pill);
  }
  .choice.segmented .option {
    flex: 1;
    justify-content: center;
    padding: var(--ds-space-2) var(--ds-space-3);
    border-radius: var(--ds-radius-pill);
  }
  .choice.segmented .option:has(input:checked) {
    background: var(--ds-glass-strong);
    box-shadow: var(--ds-elevation-1);
  }
  .choice.segmented input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  .choice.segmented .option:has(input:focus-visible) {
    outline: 2px solid var(--ds-accent);
  }
`;

export const toggle = css`
  .toggle {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
  }
  input[role='switch'] {
    appearance: none;
    position: relative;
    flex: none;
    width: 3.125rem;
    height: 1.875rem;
    margin: 0;
    border-radius: var(--ds-radius-pill);
    background: var(--ds-fill-strong);
    cursor: pointer;
    transition: background-color var(--ds-fast);
  }
  input[role='switch']::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 1.5rem;
    height: 1.5rem;
    border-radius: 50%;
    background: #fff;
    box-shadow: var(--ds-elevation-1);
    transition: transform var(--ds-fast) var(--ds-ease);
  }
  input[role='switch']:checked {
    background: var(--ds-positive);
  }
  input[role='switch']:checked::after {
    transform: translateX(1.25rem);
  }
`;

export const list = css`
  .list {
    display: flex;
    flex-direction: column;
    margin: 0;
    padding: 0;
    list-style: none;
    background: var(--ds-fill);
    border-radius: var(--ds-radius-md);
    overflow: hidden;
  }
  .list > li {
    position: relative;
  }
  /* Separators are inset to the text, so rows (and their hover fill) stay full width. */
  .list > li + li::before {
    content: '';
    position: absolute;
    top: 0;
    left: var(--ds-space-4);
    right: 0;
    border-top: 1px solid var(--ds-separator);
    pointer-events: none;
  }
  .row {
    display: flex;
    align-items: center;
    gap: var(--ds-space-3);
    width: 100%;
    min-height: var(--ds-control);
    box-sizing: border-box;
    padding: var(--ds-space-2) var(--ds-space-4);
    font: inherit;
    color: inherit;
    text-align: start;
    background: none;
    border: 0;
  }
  .row-text {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .row-title {
    font-weight: 500;
  }
  .row-subtitle {
    font-size: var(--ds-text-sm);
    color: var(--ds-fg-muted);
  }
  .trailing {
    flex: 0 1 auto;
    text-align: end;
    color: var(--ds-fg-muted);
  }
  .row-mark {
    display: inline-flex;
    color: var(--ds-fg-muted);
  }
  .interactive {
    cursor: pointer;
    transition: background-color var(--ds-fast);
  }
  .interactive:hover {
    background: var(--ds-fill);
  }
  .interactive:active {
    background: var(--ds-fill-strong);
  }
  .leading.icon-box {
    display: inline-grid;
    place-items: center;
    width: 2rem;
    height: 2rem;
    /* Centred in a thumbnail-wide slot, so titles line up whatever leads the row. */
    margin-inline: calc((var(--ds-hit) - 2rem) / 2);
    flex: none;
    border-radius: var(--ds-radius-sm);
    background: color-mix(in srgb, var(--ds-accent) 16%, transparent);
    color: var(--ds-accent);
  }
  .divider {
    width: 100%;
    margin: 0;
    border: 0;
    border-top: 1px solid var(--ds-separator);
  }
`;

export const feedback = css`
  .badge {
    display: inline-block;
    padding: 0.125rem var(--ds-space-2);
    border-radius: var(--ds-radius-pill);
    font-size: var(--ds-text-xs);
    font-weight: 600;
    background: var(--ds-fill-strong);
    color: var(--ds-fg);
  }
  .badge.tone-info {
    background: color-mix(in srgb, var(--ds-info) 18%, transparent);
    color: var(--ds-info);
  }
  .badge.tone-positive {
    background: color-mix(in srgb, var(--ds-positive) 18%, transparent);
  }
  .badge.tone-warning {
    background: color-mix(in srgb, var(--ds-warning) 18%, transparent);
  }
  .badge.tone-danger {
    background: color-mix(in srgb, var(--ds-danger) 18%, transparent);
  }
  .banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--ds-space-2) var(--ds-space-3);
    padding: var(--ds-space-3) var(--ds-space-4);
    border-radius: var(--ds-radius-md);
    background: var(--ds-fill);
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
  }
  .banner-text {
    flex: 1 1 12rem;
    display: flex;
    flex-direction: column;
  }
  .banner.tone-info {
    background: color-mix(in srgb, var(--ds-info) 14%, transparent);
  }
  .banner.tone-positive {
    background: color-mix(in srgb, var(--ds-positive) 14%, transparent);
  }
  .banner.tone-warning {
    background: color-mix(in srgb, var(--ds-warning) 14%, transparent);
  }
  .banner.tone-danger {
    background: color-mix(in srgb, var(--ds-danger) 14%, transparent);
  }
  /* Toasts float over the wall, so they are always dark glass. */
  .toast {
    display: flex;
    align-items: center;
    gap: var(--ds-space-3);
    padding: var(--ds-space-3) var(--ds-space-5);
    border-radius: var(--ds-radius-pill);
    background: color-mix(in srgb, var(--ds-grout) 72%, transparent);
    -webkit-backdrop-filter: blur(24px) saturate(1.8);
    backdrop-filter: blur(24px) saturate(1.8);
    color: #f3f4f6;
    font-weight: 500;
    box-shadow:
      0 0 0 1px rgb(255 255 255 / 12%) inset,
      var(--ds-elevation-2);
    overflow-wrap: anywhere;
    animation: ds-pop var(--ds-slow) var(--ds-ease);
  }
  .toast::before {
    content: '';
    flex: none;
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: #a2a8b4;
  }
  .toast.tone-info::before {
    background: #74c0fc;
  }
  .toast.tone-positive::before {
    background: #69db7c;
  }
  .toast.tone-warning::before {
    background: #ffc078;
  }
  .toast.tone-danger::before {
    background: #ff8787;
  }
  .spinner {
    width: 1rem;
    height: 1rem;
    border-radius: 50%;
    border: 2px solid currentColor;
    border-right-color: transparent;
    animation: ds-spin 0.8s linear infinite;
  }
  @keyframes ds-spin {
    to {
      transform: rotate(360deg);
    }
  }
  .skeleton {
    padding: var(--ds-space-4);
  }
  .skeleton span {
    display: block;
    height: 1rem;
    width: 60%;
    border-radius: var(--ds-radius-pill);
    background: var(--ds-fill-strong);
    animation: ds-pulse 1.2s ease-in-out infinite;
  }
  @keyframes ds-pulse {
    50% {
      opacity: 0.5;
    }
  }
  .progress-bar {
    height: 3px;
    border-radius: 3px;
    background: var(--ds-accent);
    transform-origin: left;
    animation: ds-progress 1s ease-in-out infinite;
  }
  @keyframes ds-progress {
    0% {
      transform: scaleX(0);
    }
    100% {
      transform: scaleX(1);
      opacity: 0.3;
    }
  }
`;

export const dialog = css`
  dialog.dialog {
    width: min(24rem, calc(100vw - 2rem));
    max-height: calc(100dvh - 2rem);
    overflow-y: auto;
    box-sizing: border-box;
    padding: var(--ds-space-5);
    border: 0;
    color: var(--ds-fg);
    animation: ds-pop var(--ds-slow) var(--ds-ease);
  }
  dialog.dialog::backdrop {
    background: var(--ds-scrim);
    -webkit-backdrop-filter: blur(6px);
    backdrop-filter: blur(6px);
  }
  .dialog-title {
    margin: 0 0 var(--ds-space-2);
    font: 700 var(--ds-text-xl) / 1.25 var(--ds-font-display);
  }
  .dialog-message {
    margin: 0 0 var(--ds-space-4);
    color: var(--ds-fg-muted);
    overflow-wrap: anywhere;
  }
  .dialog-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--ds-space-2);
    margin-top: var(--ds-space-4);
  }
`;

export const media = css`
  .avatar {
    display: inline-grid;
    place-items: center;
    flex: none;
    overflow: hidden;
    border-radius: 50%;
    background: color-mix(in srgb, var(--ds-accent) 24%, var(--ds-fill-strong));
    color: var(--ds-fg);
    font: 600 var(--ds-text-md) / 1 var(--ds-font-display);
  }
  .avatar.small {
    width: 2rem;
    height: 2rem;
    font-size: 0.75rem;
  }
  .avatar.medium {
    width: var(--ds-hit);
    height: var(--ds-hit);
  }
  .avatar.large {
    width: 4.5rem;
    height: 4.5rem;
    font-size: var(--ds-text-2xl);
  }
  .avatar img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .thumb {
    width: var(--ds-hit);
    height: var(--ds-hit);
    flex: none;
    object-fit: cover;
    border-radius: var(--ds-radius-sm);
    background: var(--ds-fill-strong);
  }
  /* A colour leading a row: the same size as a picture thumbnail, so rows line up. */
  .leading .swatch {
    width: var(--ds-hit);
    height: var(--ds-hit);
    border-radius: var(--ds-radius-sm);
  }

  .swatch {
    display: inline-block;
    flex: none;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: 6px;
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
    vertical-align: middle;
  }
  .image {
    position: relative;
    width: 100%;
    overflow: hidden;
    border-radius: var(--ds-radius-md);
    background: var(--ds-fill);
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
  }
  .image img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
`;

/** Every component, for shadow roots that render arbitrary screens. */
export const components = [
  base,
  surface,
  button,
  tabBar,
  field,
  choice,
  toggle,
  list,
  feedback,
  dialog,
  media,
];

/** Tokens plus every component. */
export const designSystem = [tokens, ...components];
