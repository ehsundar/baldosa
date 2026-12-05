/**
 * The shared BUI icon set (docs/12-server-driven-ui.md §4.2, §7), drawn as inline SVG with Lit `svg`
 * templates: 24 × 24, stroked with `currentColor`. An unknown icon name renders nothing (§9 rule 3).
 */
import { html, svg, type SVGTemplateResult, type TemplateResult } from 'lit';
import type { Icon } from '../gen/bui';

const p = (d: string): SVGTemplateResult => svg`<path d=${d}></path>`;

/** The icons this client draws: BUI 1.0's set. Newer names render no icon (§9 rule 3). */
const ICONS: Readonly<Partial<Record<Icon, SVGTemplateResult>>> = {
  add: p('M12 5v14M5 12h14'),
  admin: svg`${p('M12 3l7 3v5c0 4.5-3 8.5-7 10-4-1.5-7-5.5-7-10V6z')}${p('M9 12l2 2 4-4')}`,
  back: p('M15 5l-7 7 7 7'),
  calendar: svg`<rect x="4" y="5" width="16" height="15" rx="2"></rect>${p('M4 10h16M9 3v4M15 3v4')}`,
  check: p('M5 12l5 5 9-10'),
  chevron_right: p('M9 5l7 7-7 7'),
  clock: svg`<circle cx="12" cy="12" r="8"></circle>${p('M12 8v4l3 2')}`,
  close: p('M6 6l12 12M18 6L6 18'),
  coin: svg`<circle cx="12" cy="12" r="8"></circle>${p('M14.5 9.5a3 3 0 1 0 0 5')}`,
  colour: svg`<circle cx="12" cy="12" r="8"></circle><circle cx="9" cy="10" r="1"></circle><circle cx="14" cy="9" r="1"></circle><circle cx="15" cy="14" r="1"></circle>`,
  copy: svg`<rect x="8" y="8" width="11" height="11" rx="2"></rect>${p('M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2')}`,
  delete: p('M5 7h14M10 7V5h4v2M7 7l1 12h8l1-12'),
  edit: p('M4 20h4L19 9l-4-4L4 16zM13 7l4 4'),
  error: svg`<circle cx="12" cy="12" r="8"></circle>${p('M9 9l6 6M15 9l-6 6')}`,
  external: p('M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5'),
  flag: p('M5 21V4M5 4h11l-2 4 2 4H5'),
  gift: svg`<rect x="4" y="9" width="16" height="11" rx="1"></rect>${p('M12 9v11M4 13h16M12 9c-2-4-6-4-6-1s6 1 6 1zm0 0c2-4 6-4 6-1s-6 1-6 1z')}`,
  grid: p('M4 4h7v7H4zM13 4h7v7h-7zM4 13h7v7H4zM13 13h7v7h-7z'),
  hide: p(
    'M3 3l18 18M10.6 6.1A9 9 0 0 1 21 12a13 13 0 0 1-2.4 3.2M6.6 6.6A13 13 0 0 0 3 12s3 6 9 6a8.8 8.8 0 0 0 4.4-1.2',
  ),
  history: p('M4 12a8 8 0 1 0 2.3-5.7M4 4v4h4M12 8v4l3 2'),
  image: svg`<rect x="4" y="4" width="16" height="16" rx="2"></rect><circle cx="9" cy="9" r="1.5"></circle>${p('M20 15l-5-5-9 10')}`,
  info: svg`<circle cx="12" cy="12" r="8"></circle>${p('M12 11v5M12 8v.01')}`,
  link: p(
    'M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1',
  ),
  location: svg`${p('M12 21s-6-5.5-6-11a6 6 0 0 1 12 0c0 5.5-6 11-6 11z')}<circle cx="12" cy="10" r="2"></circle>`,
  lock: svg`<rect x="5" y="11" width="14" height="9" rx="2"></rect>${p('M8 11V8a4 4 0 0 1 8 0v3')}`,
  mail: svg`<rect x="3" y="5" width="18" height="14" rx="2"></rect>${p('M3 7l9 6 9-6')}`,
  menu: p('M4 6h16M4 12h16M4 18h16'),
  phone: p(
    'M5 4h4l2 5-2.5 1.5a11 11 0 0 0 5 5L15 13l5 2v4a1 1 0 0 1-1 1A16 16 0 0 1 4 5a1 1 0 0 1 1-1',
  ),
  refresh: p('M20 11a8 8 0 0 0-14.9-3M4 4v4h4M4 13a8 8 0 0 0 14.9 3M20 20v-4h-4'),
  search: svg`<circle cx="11" cy="11" r="6"></circle>${p('M20 20l-4.5-4.5')}`,
  settings: svg`<circle cx="12" cy="12" r="3"></circle>${p('M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M5.6 18.4l2.1-2.1M16.3 7.7l2.1-2.1')}`,
  share: p('M12 3v12M8 7l4-4 4 4M5 12v7a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-7'),
  show: svg`${p('M3 12s3-6 9-6 9 6 9 6-3 6-9 6-9-6-9-6z')}<circle cx="12" cy="12" r="2.5"></circle>`,
  sign_in: p('M10 17l5-5-5-5M15 12H3M14 4h5a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1h-5'),
  sign_out: p('M15 17l5-5-5-5M20 12H8M10 4H5a1 1 0 0 0-1 1v14a1 1 0 0 0 1 1h5'),
  ticket: p('M4 7h16v3a2 2 0 0 0 0 4v3H4v-3a2 2 0 0 0 0-4zM14 7v10'),
  user: svg`<circle cx="12" cy="8" r="4"></circle>${p('M4 21a8 8 0 0 1 16 0')}`,
  wallet: svg`${p('M4 7h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h11v3')}<circle cx="16" cy="13.5" r="1"></circle>`,
  warning: p('M12 4l9 16H3zM12 10v4M12 17v.01'),
};

/** Whether this client has a drawing for `name`. */
export function knownIcon(name: unknown): name is Icon {
  return typeof name === 'string' && Object.hasOwn(ICONS, name);
}

/** The icon as a decorative inline SVG, or `null` if the name is unknown. */
export function iconSvg(name: unknown): TemplateResult | null {
  if (!knownIcon(name)) return null;
  return html`<svg
    class="icon"
    viewBox="0 0 24 24"
    width="20"
    height="20"
    fill="none"
    stroke="currentColor"
    stroke-width="2"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
    focusable="false"
  >
    ${ICONS[name]}
  </svg>`;
}
