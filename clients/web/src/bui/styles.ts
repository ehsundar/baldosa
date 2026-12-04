/**
 * BUI layout on top of the component library (docs/12-server-driven-ui.md §7, docs/15-design-system.md).
 *
 * The server sends only semantic tokens (gaps, text styles, tones); this file maps them to library
 * tokens and lays out BUI elements and native islands. Every visual primitive (buttons, fields,
 * choices, lists, alerts, media) comes from `ui/`; nothing here defines a colour, radius or shadow
 * of its own.
 */
import { css } from 'lit';
import { ui } from '../ui';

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

  /* Stacks and gaps (BUI spacing tokens → the spacing scale). */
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
    gap: 0;
  }
  .gap-xs {
    gap: calc(var(--spacing) * 1);
  }
  .gap-s {
    gap: calc(var(--spacing) * 2);
  }
  .gap-m {
    gap: calc(var(--spacing) * 3);
  }
  .gap-l {
    gap: calc(var(--spacing) * 5);
  }
  .gap-xl {
    gap: calc(var(--spacing) * 8);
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
    font: 600 var(--text-2xl) / 1.2 var(--font-sans);
    letter-spacing: -0.025em;
  }
  .style-headline {
    font: 600 var(--text-lg) / 1.35 var(--font-sans);
    letter-spacing: -0.01em;
  }
  .style-body {
    font-size: var(--text-sm);
    line-height: 1.6;
  }
  .style-callout {
    font-size: var(--text-sm);
    line-height: 1.5;
  }
  .style-caption {
    font-size: var(--text-xs);
    line-height: 1.4;
  }
  .style-mono {
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }
  .tone-secondary {
    color: var(--muted-foreground);
  }
  .tone-positive {
    color: var(--success);
  }
  .tone-warning {
    color: var(--warning);
  }
  .tone-danger {
    color: var(--destructive);
  }
  .link {
    color: var(--brand);
    font-weight: 500;
    text-decoration: underline;
    text-underline-offset: 4px;
    cursor: pointer;
  }
  .coins {
    color: var(--coin);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  /* Sections: a muted heading over a card (settings-page style). */
  .section h2 {
    margin: 0 0 calc(var(--spacing) * 2);
    font: 500 var(--text-sm) / 1.3 var(--font-sans);
    color: var(--muted-foreground);
  }
  .section .group {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 3);
    padding: calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--card);
    box-shadow: var(--shadow-xs);
  }
  /* A form or list brings its own surfaces (fields, choice cards, an outlined list), so its
     section is not boxed twice. */
  .section .group:has(> bui-form, > bui-list) {
    padding: 0;
    border: 0;
    background: none;
    box-shadow: none;
  }
  /* A lone row in a section group sits on the group's padding; list rows keep their own. */
  .section .group > bui-row .row {
    padding-inline: 0;
    min-height: 0;
  }
  .section-footer {
    margin: calc(var(--spacing) * 2) 0 0;
    font-size: var(--text-xs);
    color: var(--muted-foreground);
  }
  .list-end {
    height: 1px;
  }
  .list-retry {
    align-self: center;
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

  /* Key-value: label/value rows, in a card unless already inside one. */
  .key-value {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2.5);
    padding: calc(var(--spacing) * 4);
    border: 1px solid var(--border);
    border-radius: var(--radius-xl);
    background: var(--card);
    font-size: var(--text-sm);
  }
  .group .key-value,
  .card .key-value {
    padding: 0;
    border: 0;
    background: none;
  }
  .kv {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: calc(var(--spacing) * 1) calc(var(--spacing) * 4);
  }
  .kv dt {
    color: var(--muted-foreground);
  }
  .kv dd {
    text-align: end;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
  }
  .colour-swatch,
  .colour-value {
    display: inline-flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
  }

  /* Empty state (shadcn/ui Empty). */
  .empty-state {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: calc(var(--spacing) * 2);
    padding: calc(var(--spacing) * 10) calc(var(--spacing) * 6);
    border: 1px dashed var(--border);
    border-radius: var(--radius-xl);
    text-align: center;
  }
  .empty-icon {
    display: grid;
    place-items: center;
    width: calc(var(--spacing) * 10);
    height: calc(var(--spacing) * 10);
    margin-bottom: calc(var(--spacing) * 2);
    border-radius: var(--radius-lg);
    background: var(--muted);
    color: var(--foreground);
  }
  .empty-icon .icon {
    width: 1.5rem;
    height: 1.5rem;
  }
  .empty-state .style-body {
    max-width: 24rem;
  }
  .empty-state bui-button {
    margin-top: calc(var(--spacing) * 2);
  }

  /* Forms and buttons inside screens. */
  .form {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 5);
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
  .stack.h > bui-button .btn,
  .empty-state bui-button .btn,
  .alert bui-button .btn {
    width: auto;
  }
  .stepper-controls {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
  }
  .stepper-controls .input {
    width: calc(var(--spacing) * 20);
    text-align: center;
    font-variant-numeric: tabular-nums;
  }
  .placeholder {
    padding: calc(var(--spacing) * 2) calc(var(--spacing) * 3);
    border: 1px dashed var(--border);
    border-radius: var(--radius-md);
    color: var(--muted-foreground);
    font-size: var(--text-sm);
  }

  /* Island: tile preview. A tile is square-cornered, like on the wall. */
  .tile-preview {
    position: relative;
    width: min(100%, 12rem);
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: 2px;
    box-shadow:
      0 0 0 1px var(--border),
      var(--shadow-md);
  }
  .tile-preview img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    transition: opacity var(--duration-fast);
  }
  .tile-preview-figure {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
    margin: 0;
  }
  .tile-preview-title {
    font-size: var(--text-sm);
    color: var(--muted-foreground);
    overflow-wrap: anywhere;
  }

  /* Island: image upload. */
  .iu-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: calc(var(--spacing) * 2);
  }
  .iu-count {
    font-size: var(--text-sm);
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
  .image-upload {
    border-radius: var(--radius-lg);
  }
  .image-upload.drag-over {
    outline: 2px dashed var(--ring);
    outline-offset: 4px;
  }
  .iu-list {
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 2);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .iu-item {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 3);
    padding: calc(var(--spacing) * 2);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    background: var(--card);
    cursor: grab;
  }
  .iu-item.failed {
    border-color: var(--destructive);
  }
  .iu-thumb {
    position: relative;
    flex: 0 0 auto;
    /* THUMB_CSS_PX in image-upload.ts. */
    width: calc(var(--spacing) * 18);
    height: calc(var(--spacing) * 18);
    overflow: hidden;
    border-radius: var(--radius-md);
    background: var(--muted);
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
    background: var(--overlay);
    color: var(--primary-foreground);
  }
  .iu-meta {
    flex: 1 1 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: calc(var(--spacing) * 1);
  }
  .iu-name {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
    font-size: var(--text-sm);
    font-weight: 500;
  }
  .iu-status {
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }
  .iu-meta progress {
    width: 100%;
    height: 0.375rem;
    accent-color: var(--primary);
  }
  .iu-actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    flex: 0 1 auto;
  }
  .iu-add {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: calc(var(--spacing) * 3);
  }
  .iu-drop-hint {
    font-size: var(--text-sm);
    color: var(--muted-foreground);
  }
  .crop-dialog {
    width: min(28rem, calc(100vw - 2rem));
  }
  .crop-stage canvas {
    display: block;
    width: 100%;
    aspect-ratio: 1;
    border-radius: var(--radius-md);
    background: var(--wall);
    touch-action: none;
    cursor: move;
  }
  .crop-controls {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 3);
  }
  .crop-zoom {
    flex: 1 1 auto;
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
    font-size: var(--text-sm);
    font-weight: 500;
  }
  .crop-zoom input {
    flex: 1 1 auto;
  }
  .crop-tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: calc(var(--spacing) * 1);
    margin: 0;
    font-size: var(--text-xs);
    color: var(--muted-foreground);
  }
  .crop-tile canvas {
    width: calc(var(--spacing) * 16);
    height: calc(var(--spacing) * 16);
    border-radius: 2px;
    box-shadow: 0 0 0 1px var(--border);
  }

  /* Island: colour picker. */
  .cp-row {
    display: flex;
    align-items: center;
    gap: calc(var(--spacing) * 2);
  }
  .cp-current {
    flex: 0 0 auto;
    width: var(--control);
    height: var(--control);
    border-radius: var(--radius-md);
    box-shadow: 0 0 0 1px var(--border) inset;
  }
  .cp-current.empty {
    background-image: linear-gradient(
      45deg,
      transparent 45%,
      var(--border) 45% 55%,
      transparent 55%
    );
  }
  .cp-hex {
    max-width: 9rem;
    font-family: var(--font-mono);
    text-transform: uppercase;
  }
  .cp-swatches {
    display: flex;
    flex-wrap: wrap;
    gap: calc(var(--spacing) * 2);
  }
  .cp-swatch {
    width: var(--control);
    height: var(--control);
    border: 0;
    border-radius: var(--radius-md);
    cursor: pointer;
    box-shadow: 0 0 0 1px var(--border) inset;
    transition: transform var(--duration-fast);
  }
  .cp-swatch:active {
    transform: scale(0.95);
  }
  .cp-swatch[aria-pressed='true'] {
    outline: 2px solid var(--foreground);
    outline-offset: 2px;
  }
  .cp-more summary {
    display: flex;
    align-items: center;
    min-height: var(--control);
    font-size: var(--text-sm);
    font-weight: 500;
    cursor: pointer;
  }
  .cp-more summary:hover {
    text-decoration: underline;
    text-underline-offset: 4px;
  }
  .cp-area {
    position: relative;
    width: 100%;
    max-width: 18rem;
    aspect-ratio: 3 / 2;
    border-radius: var(--radius-md);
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
    margin-top: calc(var(--spacing) * 3);
  }
  .cp-hue {
    width: 100%;
    max-width: 18rem;
  }

  /* Island: sign-in. */
  .gis-button {
    min-height: var(--control);
  }
  .dev-sign-in {
    padding: calc(var(--spacing) * 4);
    border: 1px dashed color-mix(in oklab, var(--warning) 60%, transparent);
    border-radius: var(--radius-lg);
  }
`;

/** Everything a `<bui-screen>` shadow root adopts: the component library, then BUI layout. */
export const buiStyles = [...ui, layout];
