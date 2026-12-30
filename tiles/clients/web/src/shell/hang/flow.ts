/**
 * Putting a picture on the wall, up to the moment it costs something (ADR-0063): a free tile, a picture,
 * its frame, a look at it in its place, and only then who it belongs to. All of it happens on the device.
 * Once they are signed in the picture is sent, an ad is made of it, and the server's screens take over
 * (`rental.choose_ad` leads to the one with the price).
 *
 * No view and no wall here: {@link HangPorts} says what it needs, `Hang.tsx` draws {@link HangState}.
 */
import type { Action, ActionResult, FormValue } from '@ehsandar/bui';
import { HttpError, randomId } from '../../api';
import type { Tile } from '../../grid/math';
import { centredCrop, finalCrop, type Crop } from '../../islands/media/crop';
import {
  cropPicture,
  decodeImage,
  headBytes,
  turned,
  type Decoded,
} from '../../islands/media/decode';
import { describeError, ImageJob, type JobDeps } from '../../islands/media/job';
import { SNIFF_BYTES, sniffImageType, formatBytes } from '../../islands/media/validate';
import type { Draft, DraftStore } from './draft';

/** The largest square kept and sent: more than the wall and the open tile ever show. */
export const PICTURE_MAX_PX = 2048;
/** Sending is tried again this many times by itself, waiting longer each time. */
export const QUIET_RETRIES = 3;
const RETRY_AFTER_MS = 1500;
const NAME_FIRST = 'Give it a name first.';
/** Signing in takes no longer than this: after it, a draft waits for "Carry on" instead of going on by itself. */
export const BACK_WITHIN_MS = 30 * 60_000;

export type Problem = 'small' | 'unreadable' | 'large' | 'type';

export type Step =
  | { readonly at: 'free' }
  | {
      readonly at: 'frame';
      readonly image: Decoded;
      readonly crop: Crop;
      /** What is wrong with its name, where it is named here too ({@link HangPorts.oneStep}). */
      readonly error?: string | null;
    }
  | { readonly at: 'place'; readonly error: string | null }
  | { readonly at: 'sign_in' }
  | {
      readonly at: 'sending';
      /** 0 … 1. */
      readonly progress: number;
      readonly error: string | null;
    }
  | { readonly at: 'problem'; readonly problem: Problem };

export interface HangState {
  readonly step: Step | null;
  readonly tile: Tile | null;
  readonly draft: Draft | null;
}

export interface HangRules {
  readonly minCropPx: number;
  readonly maxBytes: number;
  readonly titleMax: number;
}

export interface HangPorts {
  readonly drafts: DraftStore;
  readonly media: JobDeps;
  readonly rules: HangRules;
  /** The id of whoever is signed in. */
  readonly user: () => string | null;
  /** Leaves for the sign-in page and comes back to the wall. */
  readonly signIn: (method: SignInMethod) => void;
  readonly post: (
    action: string,
    body: Record<string, FormValue>,
    key: string,
  ) => Promise<ActionResult>;
  /** Runs what a result says comes next. */
  readonly run: (action: Action) => Promise<void>;
  /** `false` when the tile is known not to be free. */
  readonly isFree: (tile: Tile) => boolean | null;
  readonly findFree: (from: Tile | null, skip: ReadonlySet<string>) => Tile | null;
  readonly onChange: (state: HangState) => void;
  /** There is room to frame a picture, see it in its place and name it all at once (a wide window). */
  readonly oneStep?: () => boolean;
  readonly sleep?: (ms: number) => Promise<void>;
  readonly now?: () => number;
}

const keyOf = (t: Tile): string => `${t.x},${t.y}`;
const wait = (ms: number): Promise<void> =>
  new Promise((resolve) => {
    setTimeout(resolve, ms);
  });

/** Text for {@link Problem}s, in the design's words. */
export function problemText(problem: Problem, rules: HangRules): { title: string; text: string } {
  switch (problem) {
    case 'small':
      return {
        title: 'That one’s too small',
        text: `It would look blurred up close. Try one at least ${rules.minCropPx} pixels wide. Photos from your camera are always big enough.`,
      };
    case 'large':
      return {
        title: 'That one’s too big',
        text: `Pictures can be up to ${formatBytes(rules.maxBytes)}. Try a smaller one.`,
      };
    case 'type':
      return {
        title: 'That one won’t open',
        text: 'Try a photo saved as JPEG, PNG or WebP.',
      };
    case 'unreadable':
      return {
        title: 'That one won’t open',
        text: 'The file may be damaged. Try another picture.',
      };
  }
}

/** The ways of signing in that the flow offers. */
export type SignInMethod = 'google' | 'email';

export class HangFlow {
  private state: HangState = { step: null, tile: null, draft: null };
  /** Free tiles "Show me another" has been to. */
  private readonly seen = new Set<string>();
  /** The picture as it was chosen and how it was framed, while they may want to frame it again. */
  private original: { readonly image: Decoded; readonly crop: Crop } | null = null;
  /** The frame that the draft was cut from: framed the same, it need not be sent again. */
  private drafted: Crop | null = null;
  /** The name typed next to the frame ({@link HangPorts.oneStep}). */
  private naming = '';
  /** Counts pictures chosen, so that only the newest one goes on. */
  private choices = 0;
  /** Counts drafts thrown away, so that one being made meanwhile does not come back. */
  private forgotten = 0;
  /** Counts steps, so that something slow never answers a step that is over. */
  private turn = 0;
  /** Counts sends, so that only the newest one goes on. */
  private sends = 0;
  private job: ImageJob | null = null;
  /** Somebody's draft while nobody is signed in: not for whoever looks at the wall now. */
  private held: Draft | null = null;

  constructor(private readonly ports: HangPorts) {}

  get current(): HangState {
    return this.state;
  }

  private set(patch: Partial<HangState>): void {
    const before = this.state.step;
    this.state = { ...this.state, ...patch };
    if ('step' in patch && patch.step?.at !== before?.at) this.turn += 1;
    this.ports.onChange(this.state);
  }

  private async keep(draft: Draft): Promise<void> {
    this.set({ draft });
    await this.ports.drafts.save(draft);
  }

  private now(): number {
    return (this.ports.now ?? Date.now)();
  }

  // --- Starting, going back, leaving --------------------------------------------------------------

  /** Reads the draft of an earlier visit; goes on with it when they left it to sign in. */
  async restore(): Promise<void> {
    const draft = await this.ports.drafts.load();
    if (!draft || this.state.draft) return;
    if (draft.owner !== null && draft.owner !== this.ports.user()) this.held = draft;
    else this.set({ draft });
  }

  /** Who is signed in is known, or has changed: they may be back from signing in, or be somebody else. */
  async resume(): Promise<void> {
    const draft = this.state.draft ?? this.held;
    if (!draft) return;
    const user = this.ports.user();
    if (draft.owner !== null && draft.owner !== user) {
      // Somebody else's picture is none of theirs. Signed out it may still be the same person: it waits for them.
      this.close();
      this.held = draft;
      if (user === null) this.set({ draft: null });
      else await this.forget();
      return;
    }
    if (this.held) {
      this.held = null;
      this.set({ draft });
    }
    if (draft.leftAt === null || this.state.step) return;
    const soon = this.now() - draft.leftAt < BACK_WITHIN_MS;
    await this.keep({ ...draft, leftAt: null });
    if (user === null || !soon || this.current.step) return;
    this.set({ tile: draft.tile });
    await this.send();
  }

  /** The browser brought this very page back (its Back button): they are not leaving any more. */
  async cameBack(): Promise<void> {
    await this.stay();
  }

  private async stay(): Promise<void> {
    const draft = this.state.draft;
    if (draft && draft.leftAt !== null) await this.keep({ ...draft, leftAt: null });
  }

  /** "Find a free tile", or a tap on one. `false` when there is none around. */
  start(tile: Tile | null): boolean {
    const at = tile ?? this.ports.findFree(null, new Set());
    if (!at) return false;
    this.seen.clear();
    this.seen.add(keyOf(at));
    this.naming = '';
    this.set({ step: { at: 'free' }, tile: at });
    return true;
  }

  /** "Show me another". */
  another(): void {
    let next = this.ports.findFree(this.state.tile, this.seen);
    if (!next) {
      // Been to all of them: start over.
      this.seen.clear();
      if (this.state.tile) this.seen.add(keyOf(this.state.tile));
      next = this.ports.findFree(this.state.tile, this.seen);
    }
    if (!next) return;
    this.seen.add(keyOf(next));
    this.set({ tile: next });
  }

  close(): void {
    this.stopSending();
    void this.stay();
    // Framed and seen in its place already: it is a draft like any other, and waits for "Carry on".
    if (this.state.step?.at === 'frame' && this.ports.oneStep?.()) void this.putAside(false);
    this.release();
    if (this.state.step) this.set({ step: null, tile: null });
  }

  /** What is framed becomes the draft; `going` on with framing it, or not. */
  private async putAside(going: boolean): Promise<void> {
    const { step, tile, draft } = this.state;
    if (step?.at !== 'frame' || !tile) return;
    const { forgotten, naming } = this;
    if (draft && step.crop === this.drafted) {
      await this.renameDraft(draft, naming);
      return;
    }
    // It is drawn before this function first waits, so the picture may be let go of right after.
    const cut = this.cut(step);
    try {
      const picture = await cut;
      const now = this.state;
      if (going ? now.step?.at !== 'frame' : now.step) return;
      if (now.draft !== draft || forgotten !== this.forgotten) return;
      if (going) this.drafted = step.crop;
      await this.keep(this.draftOf(tile, picture, naming));
    } catch (err) {
      console.warn('tiles: the picture could not be kept', err);
    }
  }

  private stopSending(): void {
    this.sends += 1;
    this.job?.cancel();
    this.job = null;
  }

  private release(): void {
    this.original?.image.close();
    this.original = null;
  }

  back(): void {
    switch (this.state.step?.at) {
      case 'frame':
        if (this.ports.oneStep?.()) this.close();
        else this.set({ step: { at: 'free' } });
        break;
      case 'problem':
        // The picture they had before that one, if any.
        if (this.original) void this.frameAgain();
        else this.set({ step: { at: 'free' } });
        break;
      case 'place':
        void this.frameAgain();
        break;
      case 'sign_in':
        void this.stay();
        this.toPlace();
        break;
      default:
        this.close();
    }
  }

  /** Looking at it in its place: where it is framed too, when there is room for that. */
  private toPlace(): void {
    this.naming = this.state.draft?.title ?? '';
    if (this.ports.oneStep?.()) void this.frameAgain();
    else this.set({ step: { at: 'place', error: null } });
  }

  // --- The picture --------------------------------------------------------------------------------

  async choose(file: Blob): Promise<void> {
    this.choices += 1;
    const choice = this.choices;
    if (file.size > this.ports.rules.maxBytes) {
      this.set({ step: { at: 'problem', problem: 'large' } });
      return;
    }
    const turn = this.turn;
    const over = () => turn !== this.turn || choice !== this.choices;
    const type = sniffImageType(await headBytes(file, SNIFF_BYTES));
    let image: Decoded;
    try {
      image = await decodeImage(file);
    } catch {
      if (!over()) this.set({ step: { at: 'problem', problem: type ? 'unreadable' : 'type' } });
      return;
    }
    if (over()) {
      image.close();
      return;
    }
    if (Math.min(image.width, image.height) < this.ports.rules.minCropPx) {
      image.close();
      this.set({ step: { at: 'problem', problem: 'small' } });
      return;
    }
    this.release();
    this.original = { image, crop: centredCrop(image) };
    this.set({ step: { at: 'frame', ...this.original } });
  }

  frame(crop: Crop): void {
    const step = this.state.step;
    if (step?.at !== 'frame') return;
    this.original = { image: step.image, crop };
    this.set({ step: { ...step, crop } });
  }

  /** A quarter turn to the right, framed afresh. */
  turnPicture(): void {
    const step = this.state.step;
    if (step?.at !== 'frame') return;
    const image = turned(step.image);
    this.release();
    this.original = { image, crop: centredCrop(image) };
    this.set({ step: { at: 'frame', ...this.original } });
  }

  /** "See it on the wall": from here on there is a draft. */
  async see(): Promise<void> {
    const { tile, draft } = this.state;
    const turn = this.turn;
    const picture = await this.framed();
    if (!picture || !tile || turn !== this.turn) return;
    this.drafted = this.original?.crop ?? null;
    this.set({ step: { at: 'place', error: null } });
    await this.keep(this.draftOf(tile, picture, draft?.title ?? ''));
  }

  /** The square they framed; `null` when it could not be made (they are told) or the step is over. */
  private async framed(): Promise<Blob | null> {
    const { step } = this.state;
    if (step?.at !== 'frame') return null;
    const turn = this.turn;
    try {
      const picture = await this.cut(step);
      return turn === this.turn ? picture : null;
    } catch (err) {
      console.warn('tiles: the picture could not be cropped', err);
      if (turn === this.turn) this.set({ step: { at: 'problem', problem: 'unreadable' } });
      return null;
    }
  }

  private cut(step: { readonly image: Decoded; readonly crop: Crop }): Promise<Blob> {
    const crop = finalCrop(step.crop, step.image, this.ports.rules.minCropPx);
    return cropPicture(step.image, crop, PICTURE_MAX_PX);
  }

  private draftOf(tile: Tile, picture: Blob, title: string): Draft {
    return {
      tile,
      picture,
      title,
      key: randomId(),
      imageId: null,
      documentId: null,
      owner: this.ports.user(),
      leftAt: null,
    };
  }

  /** "Put it up" right from the frame ({@link HangPorts.oneStep}). */
  async putUpFramed(title: string): Promise<void> {
    const { step, tile, draft } = this.state;
    if (step?.at !== 'frame' || !tile) return;
    const name = title.trim();
    this.naming = name;
    if (name === '') {
      this.set({ step: { ...step, error: NAME_FIRST } });
      return;
    }
    if (draft && step.crop === this.drafted) {
      await this.hangUp({ ...draft, tile }, name);
      return;
    }
    const picture = await this.framed();
    if (!picture) return;
    this.drafted = step.crop;
    await this.hangUp(this.draftOf(tile, picture, name), name);
  }

  /** Back to the frame; after a break only the square itself is left. */
  private async frameAgain(): Promise<void> {
    if (this.original) {
      this.set({ step: { at: 'frame', ...this.original } });
      return;
    }
    const draft = this.state.draft;
    if (!draft) return;
    const turn = this.turn;
    let image: Decoded;
    try {
      image = await decodeImage(draft.picture);
    } catch (err) {
      console.warn('tiles: the draft could not be read', err);
      if (turn === this.turn) this.set({ step: { at: 'problem', problem: 'unreadable' } });
      return;
    }
    if (turn !== this.turn) {
      image.close();
      return;
    }
    this.original = { image, crop: centredCrop(image) };
    this.drafted = this.original.crop;
    this.set({ step: { at: 'frame', ...this.original } });
  }

  // --- The draft ----------------------------------------------------------------------------------

  /** "Carry on": in its place again, or on the nearest free tile. */
  carryOn(): void {
    const draft = this.state.draft;
    if (!draft) return;
    const tile = this.placeFor(draft.tile);
    this.set({ tile });
    this.toPlace();
    if (tile !== draft.tile) void this.keep({ ...draft, tile });
  }

  private placeFor(tile: Tile): Tile {
    if (this.ports.isFree(tile) !== false) return tile;
    return this.ports.findFree(tile, new Set()) ?? tile;
  }

  /** It is on the wall, or they do not want it any more. */
  async forget(): Promise<void> {
    this.forgotten += 1;
    if (!this.state.draft && !this.held) return;
    this.held = null;
    this.set({ draft: null });
    await this.ports.drafts.clear();
  }

  /** "Put it up", with its name. */
  async putUp(title: string): Promise<void> {
    const draft = this.state.draft;
    const name = title.trim();
    if (!draft || this.state.step?.at !== 'place') return;
    if (name === '') {
      this.set({ step: { at: 'place', error: NAME_FIRST } });
      return;
    }
    await this.hangUp(draft, name);
  }

  private async hangUp(draft: Draft, name: string): Promise<void> {
    // Another name is another ad: the one that was saved with the old name is not touched.
    const saved = name === draft.title ? {} : { title: name, documentId: null, key: randomId() };
    // The next step at once, so that a second tap finds nothing left to do.
    const user = this.ports.user();
    const kept = this.keep({ ...draft, ...saved, leftAt: null });
    if (user === null) this.set({ step: { at: 'sign_in' } });
    else await this.send();
    await kept;
  }

  /** The name in the field beside the frame. */
  get nameSoFar(): string {
    return this.naming;
  }

  /** It is being typed: closing keeps it with the picture. */
  type(title: string): void {
    this.naming = title;
  }

  /** The name so far, so that a closed tab does not lose it. */
  async rename(title: string): Promise<void> {
    const { draft, step } = this.state;
    if (step?.at === 'frame') {
      this.naming = title;
      if (title !== '') await this.putAside(true);
    } else if (draft) await this.renameDraft(draft, title);
  }

  private async renameDraft(draft: Draft, title: string): Promise<void> {
    if (title !== draft.title)
      await this.keep({ ...draft, title, documentId: null, key: randomId() });
  }

  /** To the sign-in page; again when they stopped it on the way and tap once more. */
  async leave(method: SignInMethod): Promise<void> {
    const draft = this.state.draft;
    if (!draft) return;
    await this.keep({ ...draft, leftAt: this.now() });
    this.ports.signIn(method);
  }

  // --- Sending ------------------------------------------------------------------------------------

  /** Sends what has not been sent yet and goes on to the price. A new send takes the place of one that hangs. */
  async send(): Promise<void> {
    if (!this.state.draft) return;
    this.stopSending();
    const send = this.sends;
    const over = () => send !== this.sends;
    this.set({ step: { at: 'sending', progress: 0, error: null } });
    for (let tried = 0; ; tried++) {
      try {
        await this.save(over);
        if (over() || !this.current.draft?.documentId) return;
        const next = await this.price(this.current.draft);
        // Closed while the server was answering: nothing opens over the wall any more.
        if (over()) return;
        await this.ports.run(next);
        if (!over()) this.close();
        return;
      } catch (err) {
        if (over()) return;
        if (err instanceof HttpError && err.status === 401) {
          this.set({ step: { at: 'sign_in' } });
          return;
        }
        console.warn('tiles: sending the picture failed', err);
        const { message, retryable } = err instanceof Failed ? err : describeError(err);
        if (!retryable || tried >= QUIET_RETRIES) {
          this.set({ step: { at: 'sending', progress: 0, error: message } });
          return;
        }
        await (this.ports.sleep ?? wait)(RETRY_AFTER_MS * 2 ** tried);
        if (over()) return;
      }
    }
  }

  /** Where the server shows what the tile costs. */
  private async price(draft: Draft): Promise<Action> {
    const { x, y } = draft.tile;
    const result = await this.ports.post(
      'rental.choose_ad',
      { document_id: draft.documentId ?? '', x: String(x), y: String(y) },
      randomId(),
    );
    if (result.status === 'ok' && result.then) return result.then;
    // They deleted the ad meanwhile: the next try makes another one.
    if (adGone(result)) {
      const now = this.state.draft;
      if (now?.key === draft.key) await this.keep({ ...now, documentId: null, key: randomId() });
    }
    throw refused(result);
  }

  /** The upload and the ad made of it, each kept as soon as it is there. */
  private async save(over: () => boolean): Promise<void> {
    if (this.state.draft?.imageId === null) await this.upload(this.state.draft, over);
    const draft = this.state.draft;
    if (over() || !draft?.imageId || draft.documentId !== null) return;
    // Nothing here depends on the tile, which may change between two tries with one key.
    const result = await this.ports.post(
      'content.document.create',
      {
        template: 'tiles.ad',
        images: [draft.imageId],
        title: draft.title,
        then: 'rental.choose_ad',
      },
      draft.key,
    );
    if (result.status !== 'ok') {
      if (!stillSaving(result)) await this.askAfresh(draft, result);
      throw refused(result);
    }
    const next = result.then;
    const id = next?.type === 'call' ? next.params?.document_id : undefined;
    if (typeof id !== 'string') throw new Failed('Something went wrong.', false);
    // They may have moved on to another picture or name meanwhile: this ad is not of that one.
    const now = this.state.draft;
    if (now?.key === draft.key) await this.keep({ ...now, documentId: id });
  }

  /** The server repeats its answer to a key, so after a refusal the next try needs another one. */
  private async askAfresh(asked: Draft, result: ActionResult): Promise<void> {
    const now = this.state.draft;
    if (now?.key !== asked.key) return;
    const gone = pictureGone(result);
    await this.keep({ ...now, key: randomId(), imageId: gone ? null : now.imageId });
  }

  private async upload(draft: Draft, over: () => boolean): Promise<void> {
    const { picture } = draft;
    const owner = this.ports.user();
    const side = await sideOf(picture);
    if (over()) return;
    const job = new ImageJob(
      { kind: 'upload', blob: picture, contentType: picture.type },
      { x: 0, y: 0, size: side },
      this.ports.media,
      (s) => {
        if (!over() && s.phase === 'uploading' && s.total > 0)
          this.set({ step: { at: 'sending', progress: s.loaded / s.total, error: null } });
      },
    );
    this.job = job;
    await job.run();
    if (over()) return;
    const { phase, imageId, error, retryable } = job.state;
    if (phase === 'failed') {
      if (job.failure instanceof HttpError && job.failure.status === 401) throw job.failure;
      throw new Failed(error ?? 'Something went wrong.', retryable);
    }
    if (imageId === null) throw new Failed('Something went wrong.', true);
    const now = this.state.draft;
    if (now?.picture === picture) await this.keep({ ...now, imageId, owner });
  }
}

/** Why sending did not work, in words for them. */
class Failed extends Error {
  constructor(
    message: string,
    readonly retryable: boolean,
  ) {
    super(message);
  }
}

/** An earlier try with the same key is not finished: its answer comes with the next one. */
function stillSaving(result: ActionResult): boolean {
  return result.status === 'error' && result.code === 'request_in_progress';
}

/** A picture that was sent long ago and never used is deleted; it is sent again. */
function pictureGone(result: ActionResult): boolean {
  return result.status === 'invalid' && 'images' in result.field_errors;
}

function adGone(result: ActionResult): boolean {
  return result.status === 'error' && result.code === 'not_found';
}

function refused(result: ActionResult): Failed {
  const text = 'banner' in result ? result.banner?.text : undefined;
  return new Failed(
    text ?? 'Something went wrong.',
    stillSaving(result) || pictureGone(result) || adGone(result),
  );
}

async function sideOf(picture: Blob): Promise<number> {
  const image = await decodeImage(picture);
  image.close();
  return Math.min(image.width, image.height);
}
