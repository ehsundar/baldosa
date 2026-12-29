import { act, render, screen as dom, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  BuiEnvProvider,
  BuiScreen,
  DEFAULT_THEME,
  type BuiHost,
  type FormValue,
  type Screen,
} from '@ehsandar/bui';
import { ColourPicker } from './ColourPicker';
import { makeImageUpload, type ImageUploadServices } from './ImageUpload';
import type { ImageInfo, MediaApi } from './media/api';
import type { PutRequest } from './media/put';
import { TilePreview } from './TilePreview';

const JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0]);

function doc(value: string[] = []): Screen {
  return {
    bui: '1.1',
    id: 'listing.edit',
    route: '/listing/edit?listing=l1',
    presentation: 'push',
    body: [
      {
        type: 'form',
        id: 'listing',
        children: [
          {
            type: 'native',
            island: 'tile_preview',
            props: { accent_color: '#E8590C', alt: 'Bakery', live: true },
            fallback: { type: 'text', text: 'no preview' },
          },
          { type: 'text_field', name: 'title', label: 'Title', value: 'Bakery' },
          {
            type: 'native',
            island: 'image_upload',
            props: {
              name: 'image_ids',
              label: 'Pictures',
              value,
              min: 1,
              max: 2,
              min_crop_px: 256,
              max_bytes: 1000,
              accepted_types: ['image/jpeg', 'image/png', 'image/webp'],
            },
            fallback: { type: 'text', text: 'no upload' },
          },
          {
            type: 'native',
            island: 'colour_picker',
            props: { name: 'accent_color', label: 'Accent colour', value: '#E8590C' },
            fallback: { type: 'text', text: 'no picker' },
          },
          {
            type: 'button',
            label: 'Save',
            style: 'primary',
            action: { type: 'submit', action_id: 'listing.save' },
          },
        ],
      },
    ],
  };
}

function setUp(statuses: ImageInfo['status'][] = ['processing', 'ready']) {
  const puts: PutRequest[] = [];
  const media = {
    createUpload: vi.fn(() =>
      Promise.resolve({
        uploadId: 'u1',
        putUrl: 'https://bucket.test/incoming/u1?sig=1',
        headers: { 'Content-Type': 'image/jpeg' },
        expiresAt: null,
      }),
    ),
    completeUpload: vi.fn(() =>
      Promise.resolve({ imageId: 'new-1', status: 'processing' as const }),
    ),
    recrop: vi.fn(() => Promise.resolve({ imageId: 'new-2', status: 'processing' as const })),
    image: vi.fn((id: string) => {
      const s = id.startsWith('new')
        ? statuses.length > 1
          ? statuses.shift()
          : statuses[0]
        : 'ready';
      return Promise.resolve<ImageInfo>({
        id,
        status: s ?? 'ready',
        failureReason: null,
        accent: s === 'ready' ? (id === 'new-1' ? '#2F9E44' : '#1971C2') : null,
        urls: new Map([[256, `https://cdn.test/i/${id}/256.webp`]]),
      });
    }),
  } satisfies MediaApi;
  const services: ImageUploadServices = {
    media,
    put: (req) => {
      puts.push(req);
      req.onProgress?.(req.body.size, req.body.size);
      return Promise.resolve();
    },
    cdnBaseUrl: 'https://cdn.test',
    variantSizes: [64, 256, 1024],
    maxSidePx: 12000,
    maxMegapixels: 60,
    decode: () =>
      Promise.resolve({
        source: {} as CanvasImageSource,
        width: 800,
        height: 600,
        close: () => undefined,
      }),
    thumbnail: () => Promise.resolve('blob:local-thumb'),
    jobDeps: { sleep: () => Promise.resolve(), pollIntervalMs: 0 },
  };
  const islands = {
    image_upload: makeImageUpload(services),
    tile_preview: TilePreview,
    colour_picker: ColourPicker,
  } as never;
  const posted: Record<string, FormValue>[] = [];
  const host = {
    postAction: (_id: string, body: Record<string, FormValue>) => {
      posted.push(body);
      return Promise.resolve({ status: 'ok' as const });
    },
    toast: vi.fn(),
    invalidate: vi.fn(),
    confirm: () => Promise.resolve(true),
  } as unknown as BuiHost;
  const show = (value: string[] = []) =>
    render(
      <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands }}>
        <BuiScreen screen={doc(value)} />
      </BuiEnvProvider>,
    );
  return { media, puts, posted, show, host, islands };
}

function file(name: string, bytes: Uint8Array<ArrayBuffer>, type: string): File {
  return new File([bytes], name, { type });
}

async function flush(): Promise<void> {
  for (let i = 0; i < 5; i += 1) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
  }
}

async function pick(files: File[]): Promise<void> {
  const input = document.querySelector<HTMLInputElement>('input[type="file"]');
  if (!input) throw new Error('no file input');
  await userEvent.upload(input, files, { applyAccept: false });
}

afterEach(() => {
  document.body.innerHTML = '';
});

describe('image upload island', () => {
  it('pick → crop → PUT → complete with the crop → processing → ready; value, tile preview and swatches follow', async () => {
    const { media, puts, posted, show } = setUp();
    show();
    await flush();
    // Nothing yet: min 1.
    await userEvent.click(dom.getByRole('button', { name: 'Save' }));
    expect(posted).toHaveLength(0);
    expect(dom.getByText('Add a picture.')).toBeTruthy();

    await pick([file('photo.jpg', JPEG, '')]);
    const dialog = await dom.findByRole('dialog');
    expect(within(dialog).getByText('Crop the tile picture')).toBeTruthy();
    expect(within(dialog).getByText('As a tile')).toBeTruthy();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Use this crop' }));
    await flush();
    await flush();

    expect(media.createUpload).toHaveBeenCalledWith('image/jpeg', JPEG.length);
    expect(puts[0]?.url).toBe('https://bucket.test/incoming/u1?sig=1');
    // The centred 600 px square of 800 × 600 is x = 100.
    expect(media.completeUpload).toHaveBeenCalledWith('u1', { x: 100, y: 0, size: 600 });
    await waitFor(() => {
      expect(
        dom.getByRole('img', { name: 'Bakery' }).querySelector('img')?.getAttribute('src'),
      ).toContain('/i/new-1/256.webp');
    });
    const swatches = within(dom.getByRole('group', { name: 'Suggested colours' })).getAllByRole(
      'button',
    );
    expect(swatches.map((s) => s.title)).toEqual(['#2F9E44', '#E8590C']);
    await userEvent.click(swatches[0]!);
    await userEvent.click(dom.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(posted[0]).toMatchObject({
        image_ids: ['new-1'],
        accent_color: '#2F9E44',
        title: 'Bakery',
      });
    });
  });

  it('refuses files over the caps with a message naming the cap', async () => {
    const { media, show } = setUp();
    show();
    await flush();
    await pick([file('big.jpg', new Uint8Array(2000).fill(0xff), 'image/jpeg')]);
    await flush();
    expect(
      dom.getByText('big.jpg: This picture is too large. Up to 1000 bytes per picture.'),
    ).toBeTruthy();
    await pick([file('anim.gif', new TextEncoder().encode('GIF89a'), 'image/gif')]);
    await flush();
    expect(dom.getByRole('alert').textContent).toContain(
      "isn't a supported picture. Use JPEG, PNG or WebP.",
    );
    expect(media.createUpload).not.toHaveBeenCalled();
  });

  it('caps the number of pictures; removing the tile makes the next one the tile', async () => {
    const { posted, show } = setUp();
    show(['a', 'b']);
    await flush();
    expect(dom.getByRole('button', { name: 'Add another picture' }).hasAttribute('disabled')).toBe(
      true,
    );
    expect(dom.getByText('2 of 2')).toBeTruthy();
    await userEvent.click(dom.getByRole('button', { name: 'Remove picture 1' }));
    await flush();
    expect(document.querySelector('[aria-live="polite"]')?.textContent).toContain(
      'The next picture is now the tile.',
    );
    await userEvent.click(dom.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(posted[0]).toMatchObject({ image_ids: ['b'] });
    });
  });

  it('re-fetching the screen with the same ids keeps the list', async () => {
    const { media, host, islands } = setUp();
    const view = render(
      <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands }}>
        <BuiScreen screen={doc(['a', 'b'])} />
      </BuiEnvProvider>,
    );
    await flush();
    const calls = media.image.mock.calls.length;
    view.rerender(
      <BuiEnvProvider env={{ host, theme: DEFAULT_THEME, islands }}>
        <BuiScreen screen={{ ...doc(['a', 'b']) }} />
      </BuiEnvProvider>,
    );
    await flush();
    expect(media.image.mock.calls.length).toBe(calls);
  });

  it('is one large button while empty, and gets the focus back when the last picture goes', async () => {
    const { show } = setUp();
    show(['a']);
    await flush();
    expect(dom.queryByRole('button', { name: 'Add a picture' })).toBeNull();
    // Nothing to reorder with one picture.
    expect(dom.queryByRole('button', { name: 'Move picture 1 later' })).toBeNull();
    await userEvent.click(dom.getByRole('button', { name: 'Remove picture 1' }));
    await flush();
    expect(document.activeElement).toBe(dom.getByRole('button', { name: 'Add a picture' }));
  });

  it('brings a removed picture back to its place with Undo', async () => {
    const { posted, show } = setUp();
    show(['a', 'b']);
    await flush();
    await userEvent.click(dom.getByRole('button', { name: 'Remove picture 1' }));
    await flush();
    await userEvent.click(dom.getByRole('button', { name: 'Undo' }));
    await flush();
    expect(dom.queryByRole('button', { name: 'Undo' })).toBeNull();
    expect(document.activeElement).toBe(dom.getByRole('button', { name: 'Remove picture 1' }));
    expect(dom.getByText('2 of 2')).toBeTruthy();
    await userEvent.click(dom.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(posted[0]).toMatchObject({ image_ids: ['a', 'b'] });
    });
  });

  it('cannot undo while another picture is being prepared, so there are never too many', async () => {
    const { show } = setUp();
    show(['a', 'b']);
    await flush();
    await userEvent.click(dom.getByRole('button', { name: 'Remove picture 2' }));
    await pick([file('c.jpg', JPEG, 'image/jpeg')]);
    const crop = await dom.findByRole('button', { name: 'Use this crop' });
    expect(dom.getByRole('button', { name: 'Undo', hidden: true }).hasAttribute('disabled')).toBe(
      true,
    );
    await userEvent.click(crop);
    await flush();
    expect(dom.getByText('2 of 2')).toBeTruthy();
  });

  it('offers no Undo once another picture took its place', async () => {
    const { show } = setUp();
    show(['a']);
    await flush();
    await userEvent.click(dom.getByRole('button', { name: 'Remove picture 1' }));
    expect(dom.getByRole('button', { name: 'Undo' })).toBeTruthy();
    await pick([file('b.jpg', JPEG, 'image/jpeg')]);
    await userEvent.click(await dom.findByRole('button', { name: 'Use this crop' }));
    await flush();
    expect(dom.queryByRole('button', { name: 'Undo' })).toBeNull();
    expect(dom.getByText('1 of 2')).toBeTruthy();
  });
});
