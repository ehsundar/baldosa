/**
 * Styling for every BUI element (docs/12-server-driven-ui.md §7). The server sends only semantic
 * tokens; they map to CSS here. Brand tokens from `/v1/ui/theme` arrive as custom properties set by
 * the shell (`--bui-accent`, `--bui-accent-dark`, `--bui-radius`); dark mode follows the system.
 */
import { css } from 'lit';

export const buiTokens = css`
  :host {
    --bui-accent-light: var(--bui-accent, #e8590c);
    --bui-tint: var(--bui-accent-light);
    --bui-bg: #ffffff;
    --bui-surface: #f3f4f6;
    --bui-fg: #14161b;
    --bui-fg-2: #5b616e;
    --bui-line: #e1e4ea;
    --bui-positive: #2f9e44;
    --bui-warning: #b35c00;
    --bui-danger: #c92a2a;
    --bui-info: #1971c2;
    --bui-r: calc(var(--bui-radius, 12) * 1px);
    --bui-gap-none: 0;
    --bui-gap-xs: 0.25rem;
    --bui-gap-s: 0.5rem;
    --bui-gap-m: 0.75rem;
    --bui-gap-l: 1.25rem;
    --bui-gap-xl: 2rem;
    color-scheme: light dark;
    font:
      1rem/1.45 system-ui,
      -apple-system,
      'Segoe UI',
      sans-serif;
    color: var(--bui-fg);
  }
  @media (prefers-color-scheme: dark) {
    :host {
      --bui-tint: var(--bui-accent-dark, #ff8a3d);
      --bui-bg: #16181d;
      --bui-surface: #22252c;
      --bui-fg: #eceef2;
      --bui-fg-2: #a2a8b4;
      --bui-line: #30343d;
      --bui-positive: #69db7c;
      --bui-warning: #ffc078;
      --bui-danger: #ff8787;
      --bui-info: #74c0fc;
    }
  }
`;

export const buiStyles = css`
  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
  bui-vstack,
  bui-hstack,
  bui-section,
  bui-list,
  bui-row,
  bui-card,
  bui-form,
  bui-key-value,
  bui-banner,
  bui-empty-state,
  bui-image,
  bui-text,
  bui-rich-text,
  bui-coin-amount,
  bui-native,
  bui-placeholder,
  bui-text-field,
  bui-text-area,
  bui-choice,
  bui-toggle,
  bui-stepper {
    display: block;
    min-width: 0;
  }
  bui-spacer {
    display: block;
    flex: 1 1 auto;
  }
  bui-hidden {
    display: none;
  }
  .stack {
    display: flex;
    min-width: 0;
  }
  .stack.v {
    flex-direction: column;
  }
  .stack.h {
    flex-direction: row;
    flex-wrap: wrap;
    align-items: center;
  }
  .stack.v.align-start {
    align-items: stretch;
  }
  .stack.v.align-centre {
    align-items: center;
    text-align: center;
  }
  .stack.v.align-end {
    align-items: flex-end;
    text-align: end;
  }
  .stack.h.align-start {
    justify-content: flex-start;
  }
  .stack.h.align-centre {
    justify-content: center;
  }
  .stack.h.align-end {
    justify-content: flex-end;
  }
  .gap-none {
    gap: var(--bui-gap-none);
  }
  .gap-xs {
    gap: var(--bui-gap-xs);
  }
  .gap-s {
    gap: var(--bui-gap-s);
  }
  .gap-m {
    gap: var(--bui-gap-m);
  }
  .gap-l {
    gap: var(--bui-gap-l);
  }
  .gap-xl {
    gap: var(--bui-gap-xl);
  }
  p,
  h2,
  dl,
  dd,
  ul,
  fieldset {
    margin: 0;
  }
  .text,
  .row-title,
  .row-subtitle,
  .btn-label,
  dd,
  dt {
    overflow-wrap: anywhere;
  }
  .style-title {
    font-size: 1.5rem;
    font-weight: 700;
    line-height: 1.2;
  }
  .style-headline {
    font-size: 1.0625rem;
    font-weight: 600;
  }
  .style-body {
    font-size: 1rem;
  }
  .style-callout {
    font-size: 0.9375rem;
  }
  .style-caption {
    font-size: 0.8125rem;
  }
  .style-mono {
    font-family: ui-monospace, 'SF Mono', Menlo, monospace;
    font-size: 0.9375rem;
  }
  .tone-secondary {
    color: var(--bui-fg-2);
  }
  .tone-positive {
    color: var(--bui-positive);
  }
  .tone-warning {
    color: var(--bui-warning);
  }
  .tone-danger {
    color: var(--bui-danger);
  }
  .link {
    color: var(--bui-tint);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .section h2 {
    font-size: 0.8125rem;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    color: var(--bui-fg-2);
    margin: 0 0 0.375rem;
  }
  .section .group {
    display: flex;
    flex-direction: column;
    gap: var(--bui-gap-s);
    background: var(--bui-surface);
    border-radius: var(--bui-r);
    padding: 0.75rem;
  }
  .section-footer {
    font-size: 0.8125rem;
    color: var(--bui-fg-2);
    margin-top: 0.375rem;
  }
  .list {
    list-style: none;
    padding: 0;
    display: flex;
    flex-direction: column;
    background: var(--bui-surface);
    border-radius: var(--bui-r);
    overflow: hidden;
  }
  .list > li + li {
    border-top: 1px solid var(--bui-line);
  }
  .skeleton {
    padding: 0.875rem 0.75rem;
  }
  .skeleton span {
    display: block;
    height: 1rem;
    width: 60%;
    border-radius: 4px;
    background: var(--bui-line);
    animation: pulse 1.2s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.5;
    }
  }
  .list-end {
    height: 1px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 0.75rem;
    width: 100%;
    min-height: 2.75rem;
    padding: 0.5rem 0.75rem;
    box-sizing: border-box;
    text-align: start;
    font: inherit;
    color: inherit;
    background: none;
    border: 0;
  }
  .section .row,
  bui-row .row {
    padding-inline: 0;
  }
  .row-text {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .row-subtitle {
    font-size: 0.875rem;
    color: var(--bui-fg-2);
  }
  .trailing {
    flex: 0 1 auto;
    text-align: end;
    color: var(--bui-fg-2);
  }
  .row-mark {
    color: var(--bui-fg-2);
    display: inline-flex;
  }
  .interactive {
    cursor: pointer;
  }
  .interactive:hover {
    background: color-mix(in srgb, var(--bui-fg) 6%, transparent);
  }
  .leading.icon-box {
    display: inline-flex;
    color: var(--bui-tint);
  }
  .thumb {
    width: 2.5rem;
    height: 2.5rem;
    object-fit: cover;
    border-radius: calc(var(--bui-r) / 2);
  }
  .divider {
    border: 0;
    border-top: 1px solid var(--bui-line);
    margin: 0;
    width: 100%;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: var(--bui-gap-s);
    padding: 1rem;
    background: var(--bui-surface);
    border-radius: var(--bui-r);
  }
  .card .card {
    background: var(--bui-bg);
  }
  .image {
    position: relative;
    width: 100%;
    overflow: hidden;
    border-radius: var(--bui-r);
    background: var(--bui-surface);
  }
  .image.aspect-square {
    aspect-ratio: 1;
  }
  .image.aspect-wide {
    aspect-ratio: 16 / 9;
  }
  .image img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .image.aspect-original img {
    height: auto;
    object-fit: contain;
  }
  .badge {
    display: inline-block;
    padding: 0.125rem 0.5rem;
    border-radius: 999px;
    font-size: 0.8125rem;
    font-weight: 600;
    background: var(--bui-line);
    color: var(--bui-fg);
  }
  .badge.tone-info {
    background: color-mix(in srgb, var(--bui-info) 18%, transparent);
    color: var(--bui-info);
  }
  .badge.tone-positive {
    background: color-mix(in srgb, var(--bui-positive) 18%, transparent);
  }
  .badge.tone-warning {
    background: color-mix(in srgb, var(--bui-warning) 18%, transparent);
  }
  .badge.tone-danger {
    background: color-mix(in srgb, var(--bui-danger) 18%, transparent);
  }
  .avatar {
    display: inline-grid;
    place-items: center;
    overflow: hidden;
    border-radius: 50%;
    background: color-mix(in srgb, var(--bui-tint) 22%, var(--bui-surface));
    color: var(--bui-fg);
    font-weight: 600;
    flex: none;
  }
  .avatar.small {
    width: 2rem;
    height: 2rem;
    font-size: 0.75rem;
  }
  .avatar.medium {
    width: 2.75rem;
    height: 2.75rem;
  }
  .avatar.large {
    width: 4.5rem;
    height: 4.5rem;
    font-size: 1.5rem;
  }
  .avatar img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .key-value {
    display: flex;
    flex-direction: column;
    gap: 0.375rem;
  }
  .kv {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0.25rem 1rem;
  }
  .kv dt {
    color: var(--bui-fg-2);
  }
  .kv dd {
    text-align: end;
  }
  .swatch {
    display: inline-block;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: 4px;
    border: 1px solid var(--bui-line);
    vertical-align: middle;
    flex: none;
  }
  .colour-swatch,
  .colour-value {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
  }
  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: var(--bui-gap-s);
    padding: 2rem 1rem;
  }
  .empty-icon {
    color: var(--bui-fg-2);
  }
  .empty-icon .icon {
    width: 2.5rem;
    height: 2.5rem;
  }
  .banner {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem 0.75rem;
    padding: 0.75rem;
    border-radius: var(--bui-r);
    background: var(--bui-surface);
    border-inline-start: 4px solid var(--bui-line);
  }
  .banner-text {
    flex: 1 1 12rem;
    display: flex;
    flex-direction: column;
  }
  .banner.tone-info {
    border-color: var(--bui-info);
  }
  .banner.tone-positive {
    border-color: var(--bui-positive);
  }
  .banner.tone-warning {
    border-color: var(--bui-warning);
  }
  .banner.tone-danger {
    border-color: var(--bui-danger);
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--bui-gap-m);
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    border: 0;
    padding: 0;
    min-width: 0;
  }
  .field label,
  .field legend {
    font-weight: 600;
    font-size: 0.9375rem;
    padding: 0;
  }
  .required {
    color: var(--bui-danger);
  }
  input[type='text'],
  input[type='email'],
  input[type='url'],
  input[type='number'],
  textarea,
  select {
    font: inherit;
    color: inherit;
    background: var(--bui-bg);
    border: 1px solid var(--bui-line);
    border-radius: calc(var(--bui-r) / 1.5);
    padding: 0.5rem 0.625rem;
    min-width: 0;
  }
  textarea {
    resize: vertical;
  }
  [aria-invalid='true'] {
    border-color: var(--bui-danger);
  }
  input:disabled,
  textarea:disabled,
  select:disabled,
  fieldset:disabled {
    opacity: 0.55;
  }
  .help {
    font-size: 0.8125rem;
    color: var(--bui-fg-2);
  }
  .field-error {
    font-size: 0.8125rem;
    color: var(--bui-danger);
  }
  .choice .options {
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
  }
  .choice.segmented .options {
    flex-direction: row;
    background: var(--bui-surface);
    border-radius: calc(var(--bui-r) / 1.5);
    padding: 2px;
  }
  .option {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-weight: 400;
    cursor: pointer;
  }
  .choice.segmented .option {
    flex: 1;
    justify-content: center;
    padding: 0.375rem 0.5rem;
    border-radius: calc(var(--bui-r) / 2);
  }
  .choice.segmented .option:has(input:checked) {
    background: var(--bui-bg);
    box-shadow: 0 1px 2px rgb(0 0 0 / 15%);
  }
  .choice.segmented input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  .choice.segmented .option:has(input:focus-visible) {
    outline: 2px solid var(--bui-tint);
  }
  .option-detail {
    margin-inline-start: auto;
    color: var(--bui-fg-2);
  }
  .toggle {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
  }
  input[role='switch'] {
    appearance: none;
    width: 2.75rem;
    height: 1.625rem;
    border-radius: 999px;
    background: var(--bui-line);
    position: relative;
    cursor: pointer;
    margin: 0;
    flex: none;
  }
  input[role='switch']::after {
    content: '';
    position: absolute;
    top: 3px;
    left: 3px;
    width: 1.25rem;
    height: 1.25rem;
    border-radius: 50%;
    background: #fff;
    transition: transform 0.15s;
  }
  input[role='switch']:checked {
    background: var(--bui-positive);
  }
  input[role='switch']:checked::after {
    transform: translateX(1.125rem);
  }
  .stepper-controls {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
  .stepper-controls input {
    width: 5rem;
    text-align: center;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    min-height: 2.75rem;
    max-width: 100%;
    padding: 0.5rem 1rem;
    border-radius: var(--bui-r);
    border: 1px solid transparent;
    font: inherit;
    font-weight: 600;
    cursor: pointer;
    text-align: center;
    background: var(--bui-surface);
    color: var(--bui-fg);
  }
  bui-button {
    display: block;
    max-width: 100%;
  }
  .stack.h > bui-button {
    display: inline-block;
  }
  bui-button .btn,
  bui-form bui-button .btn {
    width: 100%;
  }
  .stack.h > bui-button .btn {
    width: auto;
  }
  .btn.step {
    min-width: 2.75rem;
    padding: 0;
  }
  .btn.primary {
    background: var(--bui-tint);
    color: #fff;
  }
  .btn.destructive {
    background: color-mix(in srgb, var(--bui-danger) 14%, transparent);
    color: var(--bui-danger);
  }
  .btn.plain {
    background: none;
    color: var(--bui-tint);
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
    min-width: 2.75rem;
    min-height: 2.75rem;
    padding: 0 0.5rem;
    border: 0;
    border-radius: var(--bui-r);
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .icon-btn:hover,
  .btn:hover:not(:disabled) {
    filter: brightness(0.95);
  }
  .spinner {
    width: 1rem;
    height: 1rem;
    border-radius: 50%;
    border: 2px solid currentColor;
    border-right-color: transparent;
    animation: spin 0.8s linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .placeholder {
    padding: 0.5rem 0.75rem;
    border: 1px dashed var(--bui-line);
    border-radius: var(--bui-r);
    color: var(--bui-fg-2);
    font-size: 0.875rem;
  }
  .tile-preview {
    position: relative;
    width: min(100%, 12rem);
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: 2px;
    box-shadow: inset 0 0 0 1px rgb(0 0 0 / 25%);
  }
  .tile-preview img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    transition: opacity 0.15s;
  }
  .gis-button {
    min-height: 44px;
  }
  .dev-sign-in {
    padding: 0.75rem;
    border: 1px dashed var(--bui-warning);
    border-radius: var(--bui-r);
  }
  :focus-visible {
    outline: 2px solid var(--bui-tint);
    outline-offset: 2px;
  }
  @media (prefers-reduced-motion: reduce) {
    * {
      animation: none !important;
      transition: none !important;
    }
  }
`;
