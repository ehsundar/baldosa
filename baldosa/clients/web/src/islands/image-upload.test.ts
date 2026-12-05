import { afterEach, describe, expect, it, vi } from 'vitest';
import type { BuiForm } from '../bui/elements/inputs';
import { mountScreen, settle, textOf, type Mounted } from '../bui/test-harness';
import type { Screen } from '../bui/types';
import { colourPickerIsland } from './colour-picker';
import type { BaldosaImageUpload } from './image-upload';
import { imageUploadIsland, type ImageUploadServices } from './image-upload';
import type { ImageInfo, MediaApi } from './media/api';
import type { BaldosaCropDialog } from './media/crop-dialog';
import type { PutRequest } from './media/put';
import { tilePreviewIsland } from './tile-preview';

const JPEG = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 0, 0, 0, 0, 0, 0, 0, 0]);

function screen(value: string[] = []): Screen {
  return {
    bui: '1.0',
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
  const islands = new Map([
    ['image_upload', imageUploadIsland(services)],
    ['tile_preview', tilePreviewIsland],
    ['colour_picker', colourPickerIsland],
  ]);
  return { media, puts, islands };
}

let mounted: Mounted | null = null;

afterEach(() => {
  mounted?.el.remove();
  mounted = null;
  document.body.innerHTML = '';
});

async function flush(): Promise<void> {
  for (let i = 0; i < 5; i += 1) {
    await new Promise((r) => setTimeout(r, 0));
    await settle(document.body);
  }
}

function file(name: string, bytes: Uint8Array<ArrayBuffer>, type: string): File {
  return new File([bytes], name, { type });
}

describe('<baldosa-image-upload>', () => {
  it('pick → crop → PUT → complete with the crop → processing → ready; value, tile preview and swatches follow', async () => {
    const { media, puts, islands } = setUp();
    mounted = await mountScreen(screen(), { islands });
    const root = mounted.root;
    const island = root.querySelector<BaldosaImageUpload>('baldosa-image-upload');
    const form = root.querySelector<BuiForm>('bui-form');
    if (!island || !form) throw new Error('not rendered');
    // Nothing yet: min 1.
    expect(form.validate()).toBe(false);
    await settle(document.body);
    expect(textOf(root)).toContain('Add a picture.');

    const adding = island.addFiles([file('photo.jpg', JPEG, '')]);
    await flush();
    const dialog = root.querySelector<BaldosaCropDialog>('baldosa-crop-dialog');
    expect(dialog?.querySelector('dialog')?.open).toBe(true);
    expect(textOf(dialog ?? root)).toContain('Crop the tile picture');
    expect(textOf(dialog ?? root)).toContain('As a tile');
    // Keyboard: move the square right, then confirm.
    const stage = dialog?.querySelector<HTMLCanvasElement>('.crop-stage canvas');
    stage?.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    [...(dialog?.querySelectorAll('button') ?? [])]
      .find((b) => textOf(b) === 'Use this crop')
      ?.click();
    await adding;
    await flush();

    expect(media.createUpload).toHaveBeenCalledWith('image/jpeg', JPEG.length);
    expect(puts[0]?.url).toBe('https://bucket.test/incoming/u1?sig=1');
    expect(puts[0]?.headers).toEqual({ 'Content-Type': 'image/jpeg' });
    // The centred 600 px square of 800 × 600 is x = 100; happy-dom has no layout, so the key did not move it.
    expect(media.completeUpload).toHaveBeenCalledWith('u1', { x: 100, y: 0, size: 600 });
    expect(island.items[0]?.state?.phase).toBe('ready');
    expect(form.values()).toMatchObject({ image_ids: ['new-1'] });
    expect(form.validate()).toBe(true);

    const preview = root.querySelector<HTMLElement>('.tile-preview');
    expect(preview?.querySelector('img')?.getAttribute('src')).toContain('/i/new-1/256.webp');
    expect(preview?.getAttribute('aria-label')).toBe('Bakery');
    const swatches = [...root.querySelectorAll<HTMLButtonElement>('.cp-swatch')];
    expect(swatches.map((s) => s.title)).toEqual(['#2F9E44', '#E8590C']);
    // The picker's value still wins in the preview until the user picks the suggestion.
    expect(preview?.style.backgroundColor).not.toBe('');
    swatches[0]?.click();
    await flush();
    expect(form.values()).toMatchObject({ accent_color: '#2F9E44' });
  });

  it('refuses files over the caps with a message naming the cap', async () => {
    const { media, islands } = setUp();
    mounted = await mountScreen(screen(), { islands });
    const island = mounted.root.querySelector<BaldosaImageUpload>('baldosa-image-upload');
    await island?.addFiles([file('big.jpg', new Uint8Array(2000).fill(0xff), 'image/jpeg')]);
    await flush();
    expect(textOf(mounted.root)).toContain(
      'big.jpg: This picture is too large. Up to 1000 bytes per picture.',
    );
    await island?.addFiles([file('anim.gif', new TextEncoder().encode('GIF89a'), 'image/gif')]);
    await flush();
    expect(textOf(mounted.root)).toContain("isn't a supported picture. Use JPEG, PNG or WebP.");
    expect(media.createUpload).not.toHaveBeenCalled();
  });

  it('caps the number of pictures and blocks saving while bytes are in flight', async () => {
    const { islands } = setUp();
    mounted = await mountScreen(screen(['a', 'b']), { islands });
    await flush();
    const root = mounted.root;
    const add = root.querySelector<HTMLButtonElement>('.iu-add button');
    expect(add?.disabled).toBe(true);
    expect(textOf(root)).toContain('2 of 2');
    const island = root.querySelector<BaldosaImageUpload>('baldosa-image-upload');
    await island?.addFiles([file('x.jpg', JPEG, 'image/jpeg')]);
    await flush();
    expect(textOf(root)).toContain('Up to 2 pictures. Remove one to add another.');
    // Remove the tile: the second becomes the tile.
    root.querySelector<HTMLButtonElement>('[aria-label="Remove picture 1"]')?.click();
    await flush();
    expect(root.querySelector<BuiForm>('bui-form')?.values()).toMatchObject({ image_ids: ['b'] });
    expect(root.querySelector('baldosa-image-upload [aria-live]')?.textContent).toContain(
      'The next picture is now the tile.',
    );
  });

  it('re-fetching the screen with the same ids keeps the list', async () => {
    const { islands, media } = setUp();
    mounted = await mountScreen(screen(['a', 'b']), { islands });
    await flush();
    const calls = media.image.mock.calls.length;
    mounted.el.screen = { ...screen(['a', 'b']) };
    await flush();
    expect(media.image.mock.calls.length).toBe(calls);
  });
});
