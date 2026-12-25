/**
 * Saving while people write, without React or HTTP so that it can be tested: one save at a time, another
 * after it when the text has changed since, and again and again while the network is away.
 */

export type SaveState =
  /** Everything is saved. */
  | 'saved'
  /** Changed; it saves once people pause. */
  | 'waiting'
  | 'saving'
  /** The network or the server is away; it tries again by itself. */
  | 'retrying'
  /** It cannot go on by itself: the text is refused, or someone else changed it. */
  | 'stopped';

/** How one save went. */
export type SaveOutcome = 'saved' | 'retry' | 'stopped';

export interface AutosaverOptions {
  readonly delayMs: number;
  readonly save: () => Promise<SaveOutcome>;
  readonly onState: (state: SaveState) => void;
  /** Waits before a try after a failed one; the last is repeated. */
  readonly retryMs?: readonly number[];
}

const RETRY_MS = [2_000, 5_000, 15_000, 30_000] as const;

export class Autosaver {
  private edits = 0;
  private savedEdits = 0;
  private failures = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private running: Promise<SaveOutcome> | null = null;
  private stopped = false;
  private current: SaveState = 'saved';

  constructor(private readonly opts: AutosaverOptions) {}

  get state(): SaveState {
    return this.current;
  }

  /** Whether something is not saved yet. */
  get dirty(): boolean {
    return this.edits !== this.savedEdits;
  }

  /** The text changed. */
  touch(): void {
    this.edits++;
    // What was refused may be right now.
    if (this.stopped && !this.held) this.stopped = false;
    if (this.stopped) return;
    if (!this.running) this.set('waiting');
    this.schedule(this.opts.delayMs);
  }

  private held = false;

  /** Nothing saves until `release` (a conflict people have to settle). */
  hold(): void {
    this.held = true;
    this.stopped = true;
    this.clear();
    this.set('stopped');
  }

  release(): void {
    this.held = false;
    this.stopped = false;
    if (this.dirty) {
      this.set('waiting');
      this.schedule(0);
    } else this.set('saved');
  }

  /** The text on the screen is the saved one (another text was loaded). */
  reset(): void {
    this.clear();
    this.savedEdits = this.edits;
    this.failures = 0;
    this.held = false;
    this.stopped = false;
    this.set('saved');
  }

  /** Saves what there is now, without the pause; `false` when something is still not saved. */
  async flush(): Promise<boolean> {
    this.clear();
    while (this.dirty || this.running) {
      if (this.stopped) return false;
      const outcome = await this.run();
      if (outcome !== 'saved') return false;
      this.clear();
    }
    return !this.stopped;
  }

  /** Tries at once if it was waiting for the network. */
  wake(): void {
    if (this.current === 'retrying') void this.run();
  }

  dispose(): void {
    this.clear();
  }

  private set(state: SaveState): void {
    if (state === this.current) return;
    this.current = state;
    this.opts.onState(state);
  }

  private clear(): void {
    if (this.timer !== null) clearTimeout(this.timer);
    this.timer = null;
  }

  private schedule(ms: number): void {
    this.clear();
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.run();
    }, ms);
  }

  private run(): Promise<SaveOutcome> {
    if (this.running) return this.running;
    if (this.stopped) return Promise.resolve('stopped');
    const at = this.edits;
    this.set('saving');
    const p = this.opts
      .save()
      .catch((): SaveOutcome => 'retry')
      .then((outcome) => {
        this.running = null;
        if (outcome === 'saved') {
          this.failures = 0;
          this.savedEdits = at;
          if (this.stopped) return outcome;
          if (this.dirty) {
            this.set('waiting');
            this.schedule(this.opts.delayMs);
          } else {
            this.set('saved');
          }
        } else if (outcome === 'retry') {
          const waits = this.opts.retryMs ?? RETRY_MS;
          const wait = waits[Math.min(this.failures, waits.length - 1)] ?? 0;
          this.failures++;
          if (!this.stopped) {
            this.set('retrying');
            this.schedule(wait);
          }
        } else {
          this.stopped = true;
          this.clear();
          this.set('stopped');
        }
        return outcome;
      });
    this.running = p;
    return p;
  }
}
