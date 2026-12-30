import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ActionResult } from '@ehsandar/bui';
import { HttpError } from '../../api';
import type { Tile } from '../../grid/math';
import { memoryDrafts, type Draft, type DraftStore } from './draft';
import { BACK_WITHIN_MS, HangFlow, type HangPorts, type HangState } from './flow';

const cropPicture = vi.hoisted(() => vi.fn());
const closed = vi.hoisted(() => vi.fn());
vi.mock('../../islands/media/decode', async (original) => ({
  ...(await original<object>()),
  cropPicture,
  decodeImage: () => Promise.resolve({ width: 512, height: 512, source: null, close: closed }),
}));

const tile: Tile = { x: 3, y: -4 };
const saved: ActionResult = {
  status: 'ok',
  then: { type: 'call', action_id: 'rental.choose_ad', params: { document_id: 'doc-1' } },
};
const price = {
  status: 'ok',
  then: { type: 'navigate', route: '/rent/3/-4/with/doc-1' },
} satisfies ActionResult;
/** Every answer to saving the ad comes from `post`; asking for the price always works. */
const saves = () => post.mock.calls.filter(([action]) => action === 'content.document.create');
const unfinished: Draft = {
  tile,
  title: 'Boat',
  picture: new Blob(['jpeg'], { type: 'image/jpeg' }),
  key: 'key-1',
  // Its picture is there already: these tests are about what comes after.
  imageId: 'image-1',
  documentId: null,
  owner: null,
  leftAt: null,
};

let drafts: DraftStore;
let user: string | null;
let states: HangState[];
let post: ReturnType<typeof vi.fn<HangPorts['post']>>;
let run: ReturnType<typeof vi.fn<HangPorts['run']>>;
const signIn = vi.fn();

function flowOf(more: Partial<HangPorts> = {}): HangFlow {
  return new HangFlow({
    drafts,
    media: {} as HangPorts['media'],
    rules: { minCropPx: 256, maxBytes: 1000, titleMax: 80 },
    user: () => user,
    signIn,
    post,
    run,
    isFree: () => true,
    findFree: () => tile,
    onChange: (s) => states.push(s),
    sleep: () => Promise.resolve(),
    ...more,
  });
}

beforeEach(() => {
  drafts = memoryDrafts();
  user = null;
  states = [];
  post = vi.fn<HangPorts['post']>((action) =>
    Promise.resolve(action === 'rental.choose_ad' ? price : saved),
  );
  run = vi.fn<HangPorts['run']>(() => Promise.resolve());
  signIn.mockClear();
  cropPicture.mockReset();
  closed.mockClear();
  cropPicture.mockImplementation(() => Promise.resolve(new Blob(['cut'], { type: 'image/jpeg' })));
});

describe('hanging a picture', () => {
  it('offers a free tile, and another one that it has not shown yet', () => {
    const more = [tile, { x: 4, y: -4 }];
    const flow = flowOf({
      findFree: (_, skip) => more.find((t) => !skip.has(`${t.x},${t.y}`)) ?? null,
    });
    expect(flow.start(null)).toBe(true);
    expect(flow.current.tile).toEqual(tile);
    flow.another();
    expect(flow.current.tile).toEqual({ x: 4, y: -4 });
    // All seen: from the start again.
    flow.another();
    expect(flow.current.tile).toEqual(tile);
    expect(flowOf({ findFree: () => null }).start(null)).toBe(false);
  });

  it('says what is wrong with a picture', async () => {
    const flow = flowOf();
    flow.start(tile);
    await flow.choose(new Blob([new Uint8Array(1001)]));
    expect(flow.current.step).toEqual({ at: 'problem', problem: 'large' });
  });

  it('keeps the draft on the device through signing in, then sends it and goes to the price', async () => {
    await drafts.save(unfinished);
    const before = flowOf();
    await before.restore();
    before.carryOn();
    await before.putUp('Boat');
    expect(before.current.step).toEqual({ at: 'sign_in' });
    expect(post).not.toHaveBeenCalled();
    await before.leave('google');
    expect(signIn).toHaveBeenCalledOnce();

    // The page is a new one after signing in.
    user = 'ana';
    const after = flowOf();
    await after.restore();
    await after.resume();
    expect(post).toHaveBeenCalledWith(
      'content.document.create',
      expect.objectContaining({ images: ['image-1'], title: 'Boat' }),
      'key-1',
    );
    expect(post).toHaveBeenCalledWith(
      'rental.choose_ad',
      { document_id: 'doc-1', x: '3', y: '-4' },
      expect.any(String),
    );
    expect(run).toHaveBeenCalledWith(price.then);
    expect(after.current.step).toBeNull();
    // Until it is up the draft stays, so that nothing is lost.
    expect(await drafts.load()).toMatchObject({ documentId: 'doc-1', leftAt: null });
    await after.forget();
    expect(await drafts.load()).toBeNull();
  });

  it('waits on the wall when they came back without signing in', async () => {
    await drafts.save({ ...unfinished, leftAt: Date.now() });
    const flow = flowOf();
    await flow.restore();
    await flow.resume();
    expect(flow.current).toMatchObject({ step: null, draft: { leftAt: null } });
    expect(post).not.toHaveBeenCalled();
  });

  it('needs a name', async () => {
    await drafts.save(unfinished);
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    await flow.putUp('   ');
    expect(flow.current.step).toEqual({ at: 'place', error: 'Give it a name first.' });
  });

  it('tries again by itself, and never makes a second ad of one picture', async () => {
    user = 'ana';
    await drafts.save(unfinished);
    post.mockRejectedValueOnce(new Error('offline'));
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    await flow.putUp('Boat');
    expect(saves().map((c) => c[2])).toEqual(['key-1', 'key-1']);
    flow.carryOn();
    await flow.putUp('Boat');
    expect(saves()).toHaveLength(2);
  });

  it('asks to sign in again when the session is over, and shows a refusal', async () => {
    user = 'ana';
    await drafts.save(unfinished);
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    post.mockRejectedValueOnce(new HttpError(401, 'signed out', ''));
    await flow.putUp('Boat');
    expect(flow.current.step).toEqual({ at: 'sign_in' });
    post.mockResolvedValueOnce({
      status: 'error',
      banner: { text: 'You have too many pictures.' },
    } as ActionResult);
    await flow.send();
    expect(flow.current.step).toMatchObject({
      at: 'sending',
      error: 'You have too many pictures.',
    });
  });

  it('moves to a free tile when its own has gone meanwhile', async () => {
    await drafts.save(unfinished);
    const flow = flowOf({ isFree: () => false, findFree: () => ({ x: 9, y: 9 }) });
    await flow.restore();
    flow.carryOn();
    expect(flow.current.tile).toEqual({ x: 9, y: 9 });
    await vi.waitFor(async () => {
      expect(await drafts.load()).toMatchObject({ tile: { x: 9, y: 9 } });
    });
  });

  it('never shows or sends one person’s picture as another’s', async () => {
    await drafts.save({ ...unfinished, owner: 'ana', leftAt: Date.now() });
    user = 'ben';
    const flow = flowOf();
    await flow.restore();
    await flow.resume();
    expect(flow.current).toMatchObject({ step: null, draft: null });
    expect(await drafts.load()).toBeNull();
    expect(post).not.toHaveBeenCalled();
  });

  it('goes on by itself only soon after they left to sign in', async () => {
    await drafts.save({ ...unfinished, leftAt: Date.now() - BACK_WITHIN_MS });
    user = 'ana';
    const flow = flowOf();
    await flow.restore();
    await flow.resume();
    expect(flow.current).toMatchObject({ step: null, draft: { leftAt: null } });
    expect(post).not.toHaveBeenCalled();
  });

  it('can leave to sign in again after the browser’s Back button', async () => {
    await drafts.save(unfinished);
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    await flow.putUp('Boat');
    await flow.leave('google');
    await flow.cameBack();
    expect(flow.current.draft?.leftAt).toBeNull();
    // Stopped on the way: a second tap leaves again.
    await flow.leave('google');
    await flow.leave('google');
    expect(signIn).toHaveBeenCalledTimes(3);
    flow.back();
    expect(flow.current).toMatchObject({ step: { at: 'place' }, draft: { leftAt: null } });
  });

  it('keeps a signed-out person’s picture for them, out of sight', async () => {
    await drafts.save({ ...unfinished, owner: 'ana' });
    const flow = flowOf();
    await flow.restore();
    await flow.resume();
    expect(flow.current.draft).toBeNull();
    expect(states.every((s) => s.draft === null)).toBe(true);
    user = 'ana';
    await flow.resume();
    expect(flow.current.draft).toMatchObject({ title: 'Boat' });
  });

  it('asks afresh after a refusal, and with the same key while the server is still saving', async () => {
    user = 'ana';
    await drafts.save(unfinished);
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    const banner = { tone: 'danger', text: 'No.' } as const;
    post.mockResolvedValueOnce({ status: 'error', code: 'request_in_progress', banner });
    post.mockResolvedValueOnce({ status: 'error', code: 'limit', banner });
    await flow.putUp('Boat');
    expect(flow.current.step).toMatchObject({ at: 'sending', error: 'No.' });
    await flow.send();
    const keys = saves().map((c) => c[2]);
    expect(keys.slice(0, 2)).toEqual(['key-1', 'key-1']);
    expect(keys[2]).not.toBe('key-1');
    expect(run).toHaveBeenCalledOnce();
  });

  it('makes the ad again when it was deleted meanwhile', async () => {
    user = 'ana';
    await drafts.save({ ...unfinished, documentId: 'doc-0' });
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    const banner = { tone: 'danger', text: 'That ad no longer exists.' } as const;
    post.mockResolvedValueOnce({ status: 'error', code: 'not_found', banner });
    await flow.putUp('Boat');
    expect(saves()).toHaveLength(1);
    expect(saves()[0]?.[2]).not.toBe('key-1');
    expect(run).toHaveBeenCalledOnce();
  });

  it('opens nothing when it was closed while the price was on its way', async () => {
    user = 'ana';
    await drafts.save({ ...unfinished, documentId: 'doc-1' });
    const flow = flowOf();
    await flow.restore();
    flow.carryOn();
    let answer: (r: ActionResult) => void = () => undefined;
    post.mockImplementationOnce(() => new Promise((resolve) => (answer = resolve)));
    const sent = flow.putUp('Boat');
    await vi.waitFor(() => {
      expect(post).toHaveBeenCalledOnce();
    });
    flow.close();
    answer(price);
    await sent;
    expect(run).not.toHaveBeenCalled();
  });

  describe('all in one step, where there is room', () => {
    const wide = { oneStep: () => true };
    const photo = new Blob([new Uint8Array(64)]);

    it('needs a name, then goes straight on from the frame', async () => {
      const flow = flowOf(wide);
      flow.start(tile);
      await flow.choose(photo);
      expect(flow.current.step).toMatchObject({ at: 'frame' });
      await flow.putUpFramed('  ');
      expect(flow.current.step).toMatchObject({ at: 'frame', error: 'Give it a name first.' });
      await flow.putUpFramed('Boat');
      expect(flow.current.step).toEqual({ at: 'sign_in' });
      expect(await drafts.load()).toMatchObject({ title: 'Boat', tile });
      expect(states.some((s) => s.step?.at === 'place')).toBe(false);
      // "Not now" leads back to the frame, not to a step this window does not have.
      flow.back();
      await vi.waitFor(() => {
        expect(flow.current.step).toMatchObject({ at: 'frame' });
      });
    });

    it('keeps what was framed when it is closed, unless they threw it away meanwhile', async () => {
      const flow = flowOf(wide);
      flow.start(tile);
      await flow.choose(photo);
      flow.back();
      expect(flow.current.step).toBeNull();
      await vi.waitFor(async () => {
        expect(await drafts.load()).toMatchObject({ title: '', tile });
      });
      await flow.forget();

      flow.start(tile);
      await flow.choose(photo);
      let cut: (b: Blob) => void = () => undefined;
      cropPicture.mockImplementationOnce(() => new Promise((resolve) => (cut = resolve)));
      flow.close();
      // Signed out, say.
      await flow.forget();
      cut(new Blob(['cut']));
      await Promise.resolve();
      expect(flow.current.draft).toBeNull();
      expect(await drafts.load()).toBeNull();
    });

    it('keeps the name with it, and does not touch another draft that waits', async () => {
      await drafts.save(unfinished);
      const flow = flowOf(wide);
      await flow.restore();
      flow.start(tile);
      expect(flow.nameSoFar).toBe('');
      await flow.choose(photo);
      flow.type('Kite');
      expect(await drafts.load()).toEqual(unfinished);
      flow.close();
      await vi.waitFor(async () => {
        expect(await drafts.load()).toMatchObject({ title: 'Kite', documentId: null });
      });
      flow.carryOn();
      expect(flow.nameSoFar).toBe('Kite');
    });

    it('is a draft as soon as it has a name, for a tab that is closed', async () => {
      const flow = flowOf(wide);
      flow.start(tile);
      await flow.choose(photo);
      await flow.rename('Boat');
      expect(flow.current.step).toMatchObject({ at: 'frame' });
      expect(await drafts.load()).toMatchObject({ title: 'Boat', tile });
      // Framed as it was: not cut again.
      cropPicture.mockClear();
      await flow.putUpFramed('Boat');
      expect(cropPicture).not.toHaveBeenCalled();
    });

    it('goes back to the picture there was when the next one is no good', async () => {
      const flow = flowOf(wide);
      flow.start(tile);
      await flow.choose(photo);
      await flow.choose(new Blob([new Uint8Array(1001)]));
      expect(flow.current.step).toMatchObject({ at: 'problem', problem: 'large' });
      flow.back();
      expect(flow.current.step).toMatchObject({ at: 'frame' });
    });

    it('takes the newest of two pictures, whichever is read first', async () => {
      const flow = flowOf(wide);
      flow.start(tile);
      const first = flow.choose(photo);
      const second = flow.choose(photo);
      await Promise.all([first, second]);
      expect(flow.current.step).toMatchObject({ at: 'frame' });
      expect(closed).toHaveBeenCalledTimes(1);
    });

    it('does not send a draft again that is framed as it was', async () => {
      user = 'ana';
      await drafts.save(unfinished);
      const flow = flowOf(wide);
      await flow.restore();
      flow.carryOn();
      await vi.waitFor(() => {
        expect(flow.current.step).toMatchObject({ at: 'frame' });
      });
      await flow.putUpFramed('Boat');
      expect(cropPicture).not.toHaveBeenCalled();
      expect(saves().map((c) => c[2])).toEqual(['key-1']);
    });
  });

  describe('sending the picture itself', () => {
    const fresh: Draft = { ...unfinished, imageId: null };

    /** Uploads that end when the test says so. */
    function media() {
      const puts: { done: () => void; fail: (err: Error) => void; signal: AbortSignal }[] = [];
      let id = 0;
      const deps = {
        api: {
          createUpload: () =>
            Promise.resolve({ uploadId: 'u', putUrl: 'https://b', headers: {}, expiresAt: null }),
          completeUpload: () => {
            id += 1;
            return Promise.resolve({ imageId: `image-${id}` });
          },
          image: () => Promise.resolve({ status: 'ready' }),
        },
        put: ({ signal }: { signal: AbortSignal }) =>
          new Promise<void>((resolve, reject) => {
            puts.push({ done: resolve, fail: reject, signal });
            signal.addEventListener('abort', () => {
              reject(new DOMException('Cancelled.', 'AbortError'));
            });
          }),
      } as unknown as HangPorts['media'];
      return { puts, deps };
    }

    async function sending(m: ReturnType<typeof media>): Promise<HangFlow> {
      user = 'ana';
      await drafts.save(fresh);
      const flow = flowOf({ media: m.deps });
      await flow.restore();
      flow.carryOn();
      return flow;
    }

    it('uploads it once, also after a double tap, and it is theirs from then on', async () => {
      const m = media();
      const flow = await sending(m);
      const first = flow.putUp('Boat');
      const second = flow.putUp('Boat');
      await vi.waitFor(() => {
        expect(m.puts).toHaveLength(1);
      });
      m.puts[0]?.done();
      await Promise.all([first, second]);
      expect(m.puts).toHaveLength(1);
      expect(saves()).toHaveLength(1);
      expect(run).toHaveBeenCalledOnce();
      expect(await drafts.load()).toMatchObject({ owner: 'ana', documentId: 'doc-1' });
    });

    it('lets "Try again" take the place of a send that hangs', async () => {
      const m = media();
      const flow = await sending(m);
      const first = flow.putUp('Boat');
      await vi.waitFor(() => {
        expect(m.puts).toHaveLength(1);
      });
      const again = flow.send();
      await vi.waitFor(() => {
        expect(m.puts).toHaveLength(2);
      });
      expect(m.puts[0]?.signal.aborted).toBe(true);
      m.puts[1]?.done();
      await Promise.all([first, again]);
      expect(saves()).toHaveLength(1);
      expect(run).toHaveBeenCalledOnce();
    });

    it('stops when it is closed, and does not touch the picture chosen next', async () => {
      const m = media();
      const flow = await sending(m);
      let saveIt: (r: ActionResult) => void = () => undefined;
      post.mockImplementationOnce(() => new Promise((resolve) => (saveIt = resolve)));
      const sent = flow.putUp('Boat');
      await vi.waitFor(() => {
        expect(m.puts).toHaveLength(1);
      });
      m.puts[0]?.done();
      await vi.waitFor(() => {
        expect(post).toHaveBeenCalledOnce();
      });
      flow.close();
      await flow.rename('Another');
      saveIt(saved);
      await sent;
      expect(run).not.toHaveBeenCalled();
      expect(await drafts.load()).toMatchObject({ title: 'Another', documentId: null });
      await flow.forget();
      expect(await drafts.load()).toBeNull();
    });

    it('sends the picture again when the server has deleted it meanwhile', async () => {
      const m = media();
      user = 'ana';
      await drafts.save(unfinished);
      const flow = flowOf({ media: m.deps });
      await flow.restore();
      flow.carryOn();
      post.mockResolvedValueOnce({ status: 'invalid', field_errors: { images: 'Choose one.' } });
      const sent = flow.putUp('Boat');
      await vi.waitFor(() => {
        expect(m.puts).toHaveLength(1);
      });
      m.puts[0]?.done();
      await sent;
      expect(run).toHaveBeenCalledOnce();
    });

    it('asks to sign in when the session ended before the upload', async () => {
      const m = media();
      (m.deps.api as { createUpload: unknown }).createUpload = () =>
        Promise.reject(new HttpError(401, 'signed out', ''));
      const flow = await sending(m);
      await flow.putUp('Boat');
      expect(flow.current.step).toEqual({ at: 'sign_in' });
    });

    it('says what went wrong, not always "your connection"', async () => {
      const m = media();
      (m.deps.api as { createUpload: unknown }).createUpload = () =>
        Promise.reject(new HttpError(429, 'slow down', ''));
      const flow = await sending(m);
      await flow.putUp('Boat');
      expect(flow.current.step).toMatchObject({
        at: 'sending',
        error: 'Too many uploads right now. Please wait a moment and try again.',
      });
    });
  });
});
