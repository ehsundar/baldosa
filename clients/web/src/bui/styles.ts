/**
 * BUI layout on top of the design system (docs/12-server-driven-ui.md §7, docs/15-design-system.md).
 *
 * The server sends only semantic tokens (gaps, text styles, tones); this file maps them to design
 * system tokens and lays out BUI elements and native islands. Every visual primitive (buttons,
 * fields, choices, lists, banners, media) comes from `design/components.ts`; nothing here defines a
 * colour, radius or shadow of its own.
 */
import { css } from 'lit';
import { designSystem } from '../design/components';

const layout = css`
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
  bui-stepper,
  baldosa-image-upload,
  baldosa-colour-picker,
  baldosa-tile-preview {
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
  p,
  h2,
  dl,
  dd,
  ul,
  fieldset {
    margin: 0;
  }

  /* Stacks and gaps (BUI spacing tokens → design system space). */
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
    gap: var(--ds-space-0);
  }
  .gap-xs {
    gap: var(--ds-space-1);
  }
  .gap-s {
    gap: var(--ds-space-2);
  }
  .gap-m {
    gap: var(--ds-space-3);
  }
  .gap-l {
    gap: var(--ds-space-5);
  }
  .gap-xl {
    gap: var(--ds-space-6);
  }

  /* Text styles and tones. */
  .text,
  .row-title,
  .row-subtitle,
  .btn-label,
  dd,
  dt {
    overflow-wrap: anywhere;
  }
  .style-title {
    font: 700 var(--ds-text-2xl) / 1.2 var(--ds-font-display);
    letter-spacing: -0.01em;
  }
  .style-headline {
    font: 600 var(--ds-text-lg) / 1.3 var(--ds-font-display);
  }
  .style-body {
    font-size: var(--ds-text-md);
  }
  .style-callout {
    font-size: var(--ds-text-sm);
  }
  .style-caption {
    font-size: var(--ds-text-xs);
    line-height: 1.4;
  }
  .style-mono {
    font-family: var(--ds-font-mono);
    font-size: var(--ds-text-sm);
  }
  .tone-secondary {
    color: var(--ds-fg-muted);
  }
  .tone-positive {
    color: var(--ds-positive);
  }
  .tone-warning {
    color: var(--ds-warning);
  }
  .tone-danger {
    color: var(--ds-danger);
  }
  .link {
    color: var(--ds-accent);
    text-decoration: underline;
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .coins {
    color: var(--ds-coin);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* Sections, groups, cards. */
  .section h2 {
    margin: 0 0 var(--ds-space-2) var(--ds-space-1);
    font: 600 var(--ds-text-sm) / 1.3 var(--ds-font-display);
    color: var(--ds-fg-muted);
  }
  .section .group {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-2);
    padding: var(--ds-space-4);
    background: var(--ds-fill);
    border-radius: var(--ds-radius-md);
  }
  /* A form or list brings its own surfaces (fields, choice rows, a list), so its section is not
     boxed twice. */
  .section .group:has(> bui-form, > bui-list) {
    padding: 0;
    background: none;
  }
  /* A lone row in a section group sits on the group's padding; list rows keep their own. */
  .section .group > bui-row .row {
    padding-inline: 0;
  }
  .section-footer {
    margin: var(--ds-space-2) var(--ds-space-1) 0;
    font-size: var(--ds-text-xs);
    color: var(--ds-fg-muted);
  }
  .list-end {
    height: 1px;
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-2);
    padding: var(--ds-space-4);
    background: var(--ds-fill);
    border-radius: var(--ds-radius-md);
  }
  .image.aspect-square {
    aspect-ratio: 1;
  }
  .image.aspect-wide {
    aspect-ratio: 16 / 9;
  }
  .image.aspect-original img {
    height: auto;
    object-fit: contain;
  }

  /* Key-value: a quiet card of label/value rows (bare inside a group or card). */
  .key-value {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-2);
    padding: var(--ds-space-4);
    background: var(--ds-fill);
    border-radius: var(--ds-radius-md);
  }
  .group .key-value,
  .card .key-value {
    padding: 0;
    background: none;
  }
  .kv {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: var(--ds-space-1) var(--ds-space-4);
  }
  .kv dt {
    color: var(--ds-fg-muted);
  }
  .kv dd {
    text-align: end;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .colour-swatch,
  .colour-value {
    display: inline-flex;
    align-items: center;
    gap: var(--ds-space-2);
  }

  /* Empty state. */
  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--ds-space-2);
    padding: var(--ds-space-6) var(--ds-space-4);
    text-align: center;
  }
  .empty-icon {
    display: grid;
    place-items: center;
    width: 4.5rem;
    height: 4.5rem;
    margin-bottom: var(--ds-space-1);
    border-radius: 50%;
    background: var(--ds-fill);
    color: var(--ds-fg-muted);
  }
  .empty-icon .icon {
    width: 2.25rem;
    height: 2.25rem;
  }

  /* Forms and buttons inside screens. */
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-4);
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
    min-width: var(--ds-hit);
    padding: 0;
  }
  .stepper-controls {
    display: flex;
    align-items: center;
    gap: var(--ds-space-2);
  }
  .stepper-controls input {
    width: 5rem;
    text-align: center;
  }
  .placeholder {
    padding: var(--ds-space-2) var(--ds-space-3);
    border: 1px dashed var(--ds-fill-strong);
    border-radius: var(--ds-radius-md);
    color: var(--ds-fg-muted);
    font-size: var(--ds-text-sm);
  }

  /* Island: tile preview. A tile is square-cornered, like on the wall. */
  .tile-preview {
    position: relative;
    width: min(100%, 12rem);
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: 4px;
    box-shadow:
      0 0 0 1px var(--ds-separator) inset,
      var(--ds-elevation-2);
  }
  .tile-preview img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: opacity var(--ds-fast);
  }
  .tile-preview-figure {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-1);
    margin: 0;
  }
  .tile-preview-title {
    font-size: var(--ds-text-sm);
    color: var(--ds-fg-muted);
    overflow-wrap: anywhere;
  }

  /* Island: image upload. */
  .iu-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: var(--ds-space-2);
  }
  .iu-label {
    font-weight: 600;
  }
  .iu-count {
    font-size: var(--ds-text-sm);
  }
  .image-upload {
    border-radius: var(--ds-radius-md);
  }
  .image-upload.drag-over {
    outline: 2px dashed var(--ds-accent);
    outline-offset: 4px;
  }
  .iu-list {
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .iu-item {
    display: flex;
    align-items: center;
    gap: var(--ds-space-3);
    padding: var(--ds-space-2);
    border-radius: var(--ds-radius-md);
    background: var(--ds-fill);
    cursor: grab;
  }
  .iu-item.failed {
    box-shadow: 0 0 0 1px var(--ds-danger) inset;
  }
  .iu-thumb {
    position: relative;
    flex: 0 0 auto;
    width: 72px;
    height: 72px;
    overflow: hidden;
    border-radius: var(--ds-radius);
  }
  .iu-thumb img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .iu-busy {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background: var(--ds-scrim);
    color: #fff;
  }
  .iu-meta {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--ds-space-1);
  }
  .iu-name {
    display: flex;
    align-items: center;
    gap: var(--ds-space-2);
    font-weight: 600;
  }
  .iu-status {
    font-size: var(--ds-text-sm);
    overflow-wrap: anywhere;
  }
  .iu-meta progress {
    width: 100%;
    height: 0.375rem;
    accent-color: var(--ds-accent);
  }
  .iu-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    flex: 0 1 auto;
  }
  .iu-actions .icon-btn {
    min-width: 2.25rem;
    padding: 0 var(--ds-space-1);
  }
  .iu-add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--ds-space-2);
  }
  .iu-drop-hint {
    font-size: var(--ds-text-sm);
  }
  .crop-dialog {
    width: min(26rem, calc(100vw - 2rem));
  }
  .crop-stage canvas {
    display: block;
    width: 100%;
    aspect-ratio: 1;
    margin: var(--ds-space-3) 0;
    background: var(--ds-grout);
    border-radius: var(--ds-radius);
    touch-action: none;
    cursor: move;
  }
  .crop-controls {
    display: flex;
    align-items: center;
    gap: var(--ds-space-3);
  }
  .crop-zoom {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: var(--ds-space-2);
  }
  .crop-zoom input {
    flex: 1 1 auto;
    accent-color: var(--ds-accent);
  }
  .crop-tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--ds-space-1);
    margin: 0;
    font-size: 0.75rem;
    color: var(--ds-fg-muted);
  }
  .crop-tile canvas {
    width: 64px;
    height: 64px;
    border-radius: 4px;
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
  }

  /* Island: colour picker. */
  .cp-row {
    display: flex;
    align-items: center;
    gap: var(--ds-space-2);
  }
  .cp-current {
    flex: 0 0 auto;
    width: var(--ds-hit);
    height: var(--ds-hit);
    border-radius: var(--ds-radius);
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
  }
  .cp-current.empty {
    background-image: linear-gradient(
      45deg,
      transparent 45%,
      var(--ds-fill-strong) 45% 55%,
      transparent 55%
    );
  }
  .cp-hex {
    max-width: 9rem;
    font-family: var(--ds-font-mono);
    text-transform: uppercase;
  }
  .cp-swatches {
    display: flex;
    flex-wrap: wrap;
    gap: var(--ds-space-2);
  }
  .cp-swatch {
    width: var(--ds-hit);
    height: var(--ds-hit);
    border: 0;
    border-radius: 50%;
    cursor: pointer;
    box-shadow: 0 0 0 1px var(--ds-separator) inset;
    transition: transform var(--ds-fast);
  }
  .cp-swatch:active {
    transform: scale(0.92);
  }
  .cp-swatch[aria-pressed='true'] {
    outline: 2px solid var(--ds-fg);
    outline-offset: 2px;
  }
  .cp-more summary {
    display: flex;
    align-items: center;
    min-height: var(--ds-hit);
    color: var(--ds-accent);
    font-weight: 600;
    cursor: pointer;
  }
  .cp-area {
    position: relative;
    width: 100%;
    max-width: 18rem;
    aspect-ratio: 3 / 2;
    border-radius: var(--ds-radius);
    background-image:
      linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, transparent);
    touch-action: none;
    cursor: crosshair;
  }
  .cp-thumb {
    position: absolute;
    width: 1.125rem;
    height: 1.125rem;
    margin: -0.5625rem 0 0 -0.5625rem;
    border: 2px solid #fff;
    border-radius: 50%;
    box-shadow: 0 0 0 1px rgb(0 0 0 / 50%);
    pointer-events: none;
  }
  .cp-hue-label {
    display: block;
    margin-top: var(--ds-space-2);
    font-size: var(--ds-text-sm);
  }
  .cp-hue {
    width: 100%;
    max-width: 18rem;
  }

  /* Island: sign-in. */
  .gis-button {
    min-height: var(--ds-hit);
  }
  .dev-sign-in {
    padding: var(--ds-space-3);
    border: 1px dashed color-mix(in srgb, var(--ds-warning) 60%, transparent);
    border-radius: var(--ds-radius-md);
  }
`;

/** Everything a `<bui-screen>` shadow root adopts: the design system, then BUI layout. */
export const buiStyles = [...designSystem, layout];
