/** The `editor` island in a form: what it submits, how it saves, and what happens when others write too. */
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { ActionResult, FormValue, Screen } from '../protocol/types';
import { DEFAULT_THEME } from '../protocol/types';
import { BuiEnvProvider } from '../render/context';
import { BuiScreen } from '../render/screen';
import { callsTo, fakeHost, type FakeHost } from '../testing/fake-host';
import { screenFixture } from '../testing/fixtures';
import { EditorIsland } from './island';

const islands = { editor: EditorIsland };

function page(value: string, version: number, props: Record<string, unknown> = {}): Screen {
  return {
    bui: '1.5',
    id: 'page',
    route: '/page',
    presentation: 'push',
    body: [
      {
        type: 'form',
        id: 'page',
        children: [
          { type: 'hidden', name: 'version', value: version },
          {
            type: 'native',
            island: 'editor',
            props: {
              name: 'body',
              label: 'Text',
              value,
              autosave: { action_id: 'page.body', delay_ms: 20 },
              ...props,
            },
            fallback: { type: 'text', text: 'no editor' },
          },
        ],
      },
    ],
    footer: [
      {
        type: 'button',
        label: 'Publish',
        action: { type: 'submit', action_id: 'page.publish', form: 'page' },
      },
      { type: 'button', label: 'Preview', action: { type: 'navigate', route: '/preview' } },
    ],
  } as unknown as Screen;
}

function show(doc: Screen, host: FakeHost = fakeHost()) {
  const draw = (d: Screen) => (
    <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands: islands as never }}>
      <BuiScreen screen={d} />
    </BuiEnvProvider>
  );
  const view = render(draw(doc));
  return {
    host,
    unmount: view.unmount,
    refetched: (d: Screen) => {
      view.rerender(draw(d));
    },
  };
}

const text = () => screen.getByRole('textbox', { name: 'Text' });
interface WithEditor extends HTMLElement {
  editor: {
    commands: {
      insertContentAt(pos: number, content: string): boolean;
      setNodeSelection(pos: number): boolean;
    };
    state: { doc: { content: { size: number } } };
  };
}
/** Types at the end of the first line (happy-dom has no real typing into contenteditable). */
const write = (s: string) => {
  act(() => {
    (text() as WithEditor).editor.commands.insertContentAt(1, s);
  });
};
const bodies = (host: FakeHost, action: string) =>
  callsTo(host, 'postAction')
    .filter(([id]) => id === action)
    .map(([, body]) => body as Record<string, FormValue>);
const button = (name: string | RegExp) => screen.getByRole('button', { name });

describe('the editor island', () => {
  it('shows its text and blocks, offers only the tools asked for, and submits Markdown', async () => {
    const { host } = show(screenFixture('island.editor'));
    expect(within(text()).getByRole('heading', { name: 'Opening hours' })).toBeTruthy();
    expect(await screen.findByText('Skills')).toBeTruthy();
    expect(screen.getByText('Rust')).toBeTruthy();
    expect(button('Bold')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Italic' })).toBeNull();
    await userEvent.click(button('Save'));
    expect(bodies(host, 'page.save')).toEqual([
      {
        body: '## Opening hours\n\nWe open at **nine**.\n\n```tags\n{"items":["Rust","SQL"],"label":"Skills"}\n```',
      },
    ]);
  });

  it('checks its rules like any input', async () => {
    const { host } = show(page('', 1, { required: true, autosave: null }));
    await userEvent.click(button('Publish'));
    expect(bodies(host, 'page.publish')).toEqual([]);
    expect(screen.getByText(/required/i)).toBeTruthy();
    expect(text().getAttribute('aria-invalid')).toBe('true');
  });

  it('edits a block in a form, and adds one', async () => {
    const user = userEvent.setup();
    const { host } = show(screenFixture('island.editor'));
    await user.click(await screen.findByRole('button', { name: 'Edit tags' }));
    const dialog = screen.getByRole('dialog');
    const items = within(dialog).getByLabelText('Items');
    await user.clear(items);
    await user.click(within(dialog).getByRole('button', { name: 'Done' }));
    expect(within(dialog).getByText('Add at least one.')).toBeTruthy();
    await user.type(items, 'Go, C');
    await user.click(within(dialog).getByRole('button', { name: 'Done' }));
    await waitFor(() => {
      expect(screen.getByText('Go')).toBeTruthy();
    });
    await user.click(button('Save'));
    expect(bodies(host, 'page.save').at(-1)?.body).toContain(
      '{"items":["Go","C"],"label":"Skills"}',
    );
  });

  it('saves while people write, and carries the new version on', async () => {
    const host = fakeHost();
    host.nextResult = { status: 'ok', values: { version: 2 }, invalidate: ['page:1'] };
    show(page('Hello', 1), host);
    write('One ');
    await waitFor(() => {
      expect(screen.getByText('Saved')).toBeTruthy();
    });
    expect(bodies(host, 'page.body')).toEqual([{ version: 1, body: 'One Hello' }]);
    expect(callsTo(host, 'invalidate')).toEqual([[['page:1']]]);
    host.nextResult = { status: 'ok', values: { version: 3 } };
    write('Two ');
    await waitFor(() => {
      expect(bodies(host, 'page.body').at(-1)).toEqual({ version: 2, body: 'Two One Hello' });
    });
  });

  it('keeps what is being written when the screen comes back with a text it saved', async () => {
    const host = fakeHost();
    host.nextResult = { status: 'ok', values: { version: 2 } };
    const { refetched } = show(page('Hello', 1), host);
    write('One ');
    await waitFor(() => {
      expect(screen.getByText('Saved')).toBeTruthy();
    });
    const before = text();
    write('Two ');
    refetched(page('One Hello', 2));
    expect(text()).toBe(before);
    expect(text().textContent).toBe('Two One Hello');
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it("shows someone else's text when nothing is unsaved", () => {
    const { refetched } = show(page('Hello', 1));
    refetched(page('Theirs', 2));
    expect(text().textContent).toBe('Theirs');
  });

  it('asks which text stays when both changed, and saves mine over the new version', async () => {
    const user = userEvent.setup();
    const host = fakeHost();
    host.nextResult = {
      status: 'error',
      code: 'stale',
      banner: { tone: 'danger', text: 'Changed.' },
      invalidate: ['page:1'],
    };
    const { refetched } = show(page('Hello', 1), host);
    write('Mine ');
    await waitFor(() => {
      expect(callsTo(host, 'invalidate')).toHaveLength(1);
    });
    refetched(page('Theirs', 7));
    expect(screen.getByRole('alert').textContent).toContain('Someone else changed');
    expect(text().textContent).toBe('Mine Hello');
    // Nothing is published over it meanwhile.
    await user.click(button('Publish'));
    expect(bodies(host, 'page.publish')).toEqual([]);

    host.nextResult = { status: 'ok', values: { version: 8 } };
    await user.click(button('Keep mine'));
    await waitFor(() => {
      expect(bodies(host, 'page.body').at(-1)).toEqual({ version: 7, body: 'Mine Hello' });
    });
    await waitFor(() => {
      expect(screen.getByText('Saved')).toBeTruthy();
    });
  });

  it('goes on by itself when only something else of the page changed', async () => {
    const host = fakeHost();
    host.nextResult = {
      status: 'error',
      code: 'stale',
      banner: { tone: 'danger', text: 'Changed.' },
      invalidate: ['page:1'],
    };
    const { refetched } = show(page('Hello', 1), host);
    write('Mine ');
    await waitFor(() => {
      expect(callsTo(host, 'invalidate')).toHaveLength(1);
    });
    host.nextResult = { status: 'ok', values: { version: 8 } };
    refetched(page('Hello', 7));
    await waitFor(() => {
      expect(bodies(host, 'page.body').at(-1)).toEqual({ version: 7, body: 'Mine Hello' });
    });
  });

  it('saves before publishing, and the form keeps its text', async () => {
    const user = userEvent.setup();
    const host = fakeHost({
      postAction(actionId, body, key, from) {
        host.calls.push({ method: 'postAction', args: [actionId, body, key, from] });
        return Promise.resolve({
          status: 'ok',
          values: { version: Number(body.version) + 1 },
        } as ActionResult);
      },
    });
    show(page('Hello', 1, { autosave: { action_id: 'page.body', delay_ms: 60_000 } }), host);
    const before = text();
    write('New ');
    await user.click(button('Publish'));
    expect(callsTo(host, 'postAction').map(([id, body]) => [id, body])).toEqual([
      ['page.body', { version: 1, body: 'New Hello' }],
      ['page.publish', { version: 2, body: 'New Hello' }],
    ]);
    expect(text()).toBe(before);
  });

  it('asks before leaving with something unsaved', async () => {
    const user = userEvent.setup();
    const host = fakeHost({ confirm: (c) => Promise.resolve(c.title === '') });
    host.nextResult = new Error('offline');
    show(page('Hello', 1), host);
    write('New ');
    await user.click(button('Preview'));
    expect(callsTo(host, 'navigate')).toEqual([]);
    host.nextResult = { status: 'ok' };
    await user.click(button('Preview'));
    expect(callsTo(host, 'navigate')).toEqual([['/preview', null]]);
  });

  it('saves what is left when the screen goes away', async () => {
    const host = fakeHost();
    const { unmount } = show(
      page('Hello', 4, { autosave: { action_id: 'page.body', delay_ms: 60_000 } }),
      host,
    );
    write('Last ');
    unmount();
    await waitFor(() => {
      expect(bodies(host, 'page.body')).toEqual([{ version: 4, body: 'Last Hello' }]);
    });
  });

  it('switches to Markdown and back', async () => {
    const user = userEvent.setup();
    const { host } = show(page('Hello', 1));
    await user.click(button('More'));
    await user.click(screen.getByRole('menuitemcheckbox', { name: /Edit as Markdown/ }));
    const source = screen.getByRole('textbox', { name: 'Text, as Markdown' });
    await user.clear(source);
    await user.type(source, '# Big');
    await user.click(button('More'));
    await user.click(screen.getByRole('menuitemcheckbox', { name: /Edit as Markdown/ }));
    expect(within(text()).getByRole('heading', { name: 'Big' })).toBeTruthy();
    await waitFor(() => {
      expect(bodies(host, 'page.body').at(-1)?.body).toBe('# Big');
    });
  });
});
