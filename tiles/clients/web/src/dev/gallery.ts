/**
 * `/dev/gallery` (development builds only): every conformance fixture as a screen, to compare
 * renderers side by side (bui/docs/server-driven-ui.md §14). Actions sent from gallery screens never
 * reach the API: they answer with a toast describing the request, and `ActionResult` fixtures are
 * applied by a "Run" button.
 */
import type { LocalScreens } from '../shell/navigator';
import {
  BUI_VERSION,
  type ActionResult,
  type Component,
  type FormValue,
  type Screen,
} from '@ehsandar/bui';
import { FIXTURES, type Fixture } from './fixtures';

export const GALLERY_ROUTE = '/dev/gallery';
const RESULT_ACTION = 'dev.gallery.result';

const GROUP_TITLES: Readonly<Record<string, string>> = {
  component: 'Components',
  island: 'Islands',
  action: 'Actions',
  result: 'Action results',
  state: 'States',
  screen: 'Screens',
  theme: 'Theme',
  compat: 'Compatibility (newer server)',
};

function indexScreen(): Screen {
  const groups = new Map<string, Fixture[]>();
  for (const f of FIXTURES) {
    const g = f.name.split('.')[0] ?? f.name;
    groups.set(g, [...(groups.get(g) ?? []), f]);
  }
  const body: Component[] = [
    {
      type: 'text',
      text: `${FIXTURES.length} conformance fixtures from bui/contracts/bui-fixtures/.`,
      style: 'callout',
      tone: 'secondary',
    },
  ];
  for (const [group, fixtures] of groups) {
    body.push({
      type: 'section',
      title: GROUP_TITLES[group] ?? group,
      children: [
        {
          type: 'list',
          id: `gallery-${group}`,
          rows: fixtures.map((f) => ({
            title: f.name,
            subtitle: f.description,
            action: { type: 'navigate', route: `${GALLERY_ROUTE}/${f.name}` },
          })),
        },
      ],
    });
  }
  return {
    bui: BUI_VERSION,
    id: 'dev.gallery',
    route: GALLERY_ROUTE,
    presentation: 'push',
    title: 'BUI gallery',
    body,
  };
}

function describe(f: Fixture): Component {
  return { type: 'banner', tone: 'info', title: f.name, text: f.description };
}

function resultScreen(f: Fixture): Screen {
  return {
    bui: BUI_VERSION,
    id: f.name,
    route: `${GALLERY_ROUTE}/${f.name}`,
    presentation: 'push',
    title: f.name,
    body: [
      describe(f),
      {
        type: 'form',
        id: 'result',
        children: [
          { type: 'text_field', name: 'title', label: 'Title', value: 'A title' },
          { type: 'text_field', name: 'link_url', label: 'Link', keyboard: 'url' },
          {
            type: 'button',
            label: 'Run',
            style: 'primary',
            action: { type: 'submit', action_id: RESULT_ACTION, extra: { fixture: f.name } },
          },
        ],
      },
    ],
  };
}

function themeScreen(f: Fixture): Screen {
  const doc = f.doc as unknown as Record<string, unknown>;
  return {
    bui: BUI_VERSION,
    id: f.name,
    route: `${GALLERY_ROUTE}/${f.name}`,
    presentation: 'push',
    title: f.name,
    body: [
      describe(f),
      {
        type: 'key_value',
        items: Object.entries(doc).map(([label, value]) => ({
          label,
          value: { type: 'text', value: typeof value === 'string' ? value : JSON.stringify(value) },
        })),
      },
      { type: 'coin_amount', amount: 300, style: 'title' },
      { type: 'coin_amount', amount: 1, signed: true, tone: 'positive' },
    ],
  };
}

/** A synthetic next page for `state.loading` (`/wallet?cursor=c2`). */
function pageScreen(route: string): Screen {
  return {
    bui: BUI_VERSION,
    id: 'dev.gallery.page',
    route,
    presentation: 'push',
    body: [
      {
        type: 'list',
        id: 'history',
        rows: [
          {
            title: 'Welcome bonus',
            trailing: { type: 'value', value: { type: 'coins', value: 100 } },
          },
          {
            title: 'Extended tile 3, -4',
            trailing: { type: 'value', value: { type: 'coins', value: -70 } },
          },
        ],
      },
    ],
  };
}

export const gallery: LocalScreens = {
  screen(route) {
    if (route === GALLERY_ROUTE) return indexScreen();
    if (route.startsWith('/wallet?cursor=')) return pageScreen(route);
    if (!route.startsWith(`${GALLERY_ROUTE}/`)) return null;
    const f = FIXTURES.find((x) => `${GALLERY_ROUTE}/${x.name}` === route);
    if (!f) return null;
    if (f.kind === 'action_result') return resultScreen(f);
    if (f.kind === 'theme') return themeScreen(f);
    return { ...(f.doc as Screen), route };
  },
  action(
    actionId: string,
    body: Record<string, FormValue>,
    fromRoute: string,
  ): ActionResult | null {
    if (!fromRoute.startsWith(GALLERY_ROUTE)) return null;
    if (actionId === RESULT_ACTION) {
      const f = FIXTURES.find((x) => x.name === body.fixture);
      if (f?.kind === 'action_result') return f.doc as ActionResult;
    }
    return {
      status: 'ok',
      toast: { text: `POST /v1/ui/actions/${actionId} ${JSON.stringify(body)}`, tone: 'info' },
    };
  },
};
