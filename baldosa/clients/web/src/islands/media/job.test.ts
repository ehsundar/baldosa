import { describe, expect, it, vi } from 'vitest';
import { HttpError } from '../../bui/api';
import type { ImageInfo } from './api';
import { ImageJob, PROCESSING_FAILED, describeError, type JobDeps, type JobState } from './job';
import { PutError, type PutFn, type PutRequest } from './put';

const crop = { x: 10, y: 20, size: 300 };
const blob = new Blob([new Uint8Array(1000)], { type: 'image/jpeg' });

function info(id: string, status: ImageInfo['status'], extra: Partial<ImageInfo> = {}): ImageInfo {
  return { id, status, failureReason: null, accent: null, urls: new Map(), ...extra };
}

function harness(opts: { put?: PutFn; statuses?: ImageInfo['status'][] } = {}) {
  const statuses = [...(opts.statuses ?? ['processing', 'ready'])];
  const clock = { t: 0 };
  let slots = 0;
  const api = {
    createUpload: vi.fn(() => {
      slots += 1;
      return Promise.resolve({
        uploadId: `u${slots}`,
        putUrl: `https://bucket.test/incoming/u${slots}?sig=x`,
        headers: { 'Content-Type': 'image/jpeg', 'x-amz-meta-user': 'u-1' },
        expiresAt: clock.t + 15 * 60_000,
      });
    }),
    completeUpload: vi.fn(() =>
      Promise.resolve({ imageId: 'img-1', status: 'processing' as const }),
    ),
    image: vi.fn((id: string) => {
      const s = statuses.length > 1 ? statuses.shift() : statuses[0];
      return Promise.resolve(
        info(id, s ?? 'processing', s === 'ready' ? { accent: '#2F9E44' } : {}),
      );
    }),
    recrop: vi.fn(() => Promise.resolve({ imageId: 'img-2', status: 'processing' as const })),
  };
  const puts: PutRequest[] = [];
  const put: PutFn =
    opts.put ??
    ((req) => {
      puts.push(req);
      req.onProgress?.(500, 1000);
      req.onProgress?.(1000, 1000);
      return Promise.resolve();
    });
  const states: JobState[] = [];
  const deps: JobDeps = {
    api,
    put: (req) => {
      if (opts.put) puts.push(req);
      return put(req);
    },
    now: () => clock.t,
    sleep: (ms) => {
      clock.t += ms;
      return Promise.resolve();
    },
  };
  return { api, puts, states, deps, clock };
}

type Harness = ReturnType<typeof harness>;

function upload(h: Harness): ImageJob {
  return new ImageJob({ kind: 'upload', blob, contentType: 'image/jpeg' }, crop, h.deps, (s) =>
    h.states.push(s),
  );
}

describe('ImageJob (upload state machine)', () => {
  it('slot → PUT with the slot headers and progress → complete with the crop → poll until ready', async () => {
    const h = harness();
    const job = upload(h);
    await job.run();
    expect(h.api.createUpload).toHaveBeenCalledWith('image/jpeg', 1000);
    expect(h.puts).toHaveLength(1);
    expect(h.puts[0]?.url).toBe('https://bucket.test/incoming/u1?sig=x');
    expect(h.puts[0]?.headers).toEqual({ 'Content-Type': 'image/jpeg', 'x-amz-meta-user': 'u-1' });
    expect(h.puts[0]?.body).toBe(blob);
    expect(h.api.completeUpload).toHaveBeenCalledWith('u1', crop);
    expect(h.api.image).toHaveBeenCalledTimes(2);
    expect(job.state).toMatchObject({ phase: 'ready', imageId: 'img-1', error: null });
    expect(job.state.info?.accent).toBe('#2F9E44');
    const phases = [...new Set(h.states.map((s) => s.phase))];
    expect(phases).toEqual(['requesting', 'uploading', 'completing', 'processing', 'ready']);
    expect(h.states.some((s) => s.phase === 'uploading' && s.loaded === 500)).toBe(true);
  });

  it('polls every 500 ms for 30 s, then reports slow; checkAgain resumes', async () => {
    const h = harness({ statuses: ['processing'] });
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({ phase: 'processing', slow: true, imageId: 'img-1' });
    // 30 000 ms / 500 ms + the first request.
    expect(h.api.image).toHaveBeenCalledTimes(61);
    h.api.image.mockImplementation((id: string) => Promise.resolve(info(id, 'ready')));
    await job.checkAgain();
    expect(job.state).toMatchObject({ phase: 'ready', slow: false });
  });

  it('a failed processing is final, with the server reason', async () => {
    const h = harness({ statuses: ['processing', 'failed'] });
    h.api.image.mockImplementationOnce((id: string) => Promise.resolve(info(id, 'processing')));
    h.api.image.mockImplementation((id: string) =>
      Promise.resolve(info(id, 'failed', { failureReason: 'Crop is too small' })),
    );
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({
      phase: 'failed',
      error: 'Crop is too small',
      retryable: false,
    });
    h.api.image.mockImplementation((id: string) => Promise.resolve(info(id, 'failed')));
    const again = upload(h);
    await again.run();
    expect(again.state.error).toBe(PROCESSING_FAILED);
  });

  it('keeps polling through network blips', async () => {
    const h = harness();
    h.api.image
      .mockImplementationOnce(() => Promise.reject(new TypeError('offline')))
      .mockImplementationOnce((id: string) => Promise.resolve(info(id, 'ready')));
    const job = upload(h);
    await job.run();
    expect(job.state.phase).toBe('ready');
  });

  it('retries a failed PUT with the same slot, without a new slot request', async () => {
    let fail = true;
    const h = harness({
      put: () => {
        if (fail) {
          fail = false;
          return Promise.reject(new PutError(0));
        }
        return Promise.resolve();
      },
    });
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({ phase: 'failed', retryable: true });
    expect(job.state.error).toBe('Check your connection and try again.');
    await job.retry();
    expect(job.state.phase).toBe('ready');
    expect(h.api.createUpload).toHaveBeenCalledTimes(1);
    expect(h.puts).toHaveLength(2);
  });

  it('asks for a new slot when the signature was refused or the slot expired', async () => {
    let fail = true;
    const h = harness({
      put: () => {
        if (fail) {
          fail = false;
          return Promise.reject(new PutError(403));
        }
        return Promise.resolve();
      },
    });
    const job = upload(h);
    await job.run();
    await job.retry();
    expect(h.api.createUpload).toHaveBeenCalledTimes(2);
    expect(h.puts[1]?.url).toContain('/u2?');
    expect(job.state.phase).toBe('ready');

    // Expired: a complete that failed long after the PUT re-uploads under a new slot.
    const h2 = harness();
    h2.api.completeUpload.mockImplementationOnce(() => Promise.reject(new TypeError('offline')));
    const job2 = upload(h2);
    await job2.run();
    expect(job2.state.phase).toBe('failed');
    h2.clock.t += 20 * 60_000;
    await job2.retry();
    expect(h2.api.createUpload).toHaveBeenCalledTimes(2);
    expect(h2.puts).toHaveLength(2);
    expect(job2.state.phase).toBe('ready');
  });

  it('does not re-send bytes when only completing failed', async () => {
    const h = harness();
    h.api.completeUpload.mockImplementationOnce(() =>
      Promise.reject(new HttpError(503, null, 'down')),
    );
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({ phase: 'failed', retryable: true });
    await job.retry();
    expect(h.puts).toHaveLength(1);
    expect(h.api.completeUpload).toHaveBeenCalledTimes(2);
    expect(job.state.phase).toBe('ready');
  });

  it('starts over when the slot is gone (404 on complete)', async () => {
    const h = harness();
    h.api.completeUpload.mockImplementationOnce(() =>
      Promise.reject(new HttpError(404, 'not_found', 'gone')),
    );
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({ phase: 'failed', retryable: true });
    await job.retry();
    expect(h.api.createUpload).toHaveBeenCalledTimes(2);
    expect(job.state.phase).toBe('ready');
  });

  it('shows the server message for refused uploads and does not offer a retry', async () => {
    const h = harness();
    h.api.createUpload.mockImplementationOnce(() =>
      Promise.reject(new HttpError(413, 'file_too_large', 'POST: 413', 'Up to 25 MB per picture.')),
    );
    const job = upload(h);
    await job.run();
    expect(job.state).toMatchObject({
      phase: 'failed',
      error: 'Up to 25 MB per picture.',
      retryable: false,
    });
    await job.retry();
    expect(h.api.createUpload).toHaveBeenCalledTimes(1);
  });

  it('cancel aborts the PUT and ends in cancelled', async () => {
    let started: (signal: AbortSignal) => void = () => undefined;
    const h = harness({
      put: (req) =>
        new Promise((_, reject) => {
          if (req.signal) started(req.signal);
          req.signal?.addEventListener('abort', () => {
            reject(new DOMException('x', 'AbortError'));
          });
        }),
    });
    const signalSeen = new Promise<AbortSignal>((r) => {
      started = r;
    });
    const job = upload(h);
    const running = job.run();
    const signal = await signalSeen;
    job.cancel();
    await running;
    expect(signal.aborted).toBe(true);
    expect(job.state.phase).toBe('cancelled');
    expect(h.api.completeUpload).not.toHaveBeenCalled();
    // A cancelled job never starts again.
    await job.run();
    expect(h.api.createUpload).toHaveBeenCalledTimes(1);
  });

  it('re-crop: one call, a new image id, then polling', async () => {
    const h = harness();
    const job = new ImageJob({ kind: 'recrop', imageId: 'img-1' }, crop, h.deps);
    expect(job.state.phase).toBe('completing');
    await job.run();
    expect(h.api.recrop).toHaveBeenCalledWith('img-1', crop);
    expect(h.api.createUpload).not.toHaveBeenCalled();
    expect(job.state).toMatchObject({ phase: 'ready', imageId: 'img-2' });
  });

  it('existing images only poll', async () => {
    const h = harness({ statuses: ['ready'] });
    const job = new ImageJob({ kind: 'existing', imageId: 'old' }, crop, h.deps);
    expect(job.state).toMatchObject({ phase: 'processing', imageId: 'old' });
    await job.run();
    expect(h.api.image).toHaveBeenCalledWith('old');
    expect(job.state.phase).toBe('ready');
  });
});

describe('describeError', () => {
  it('maps transport failures to messages and retryability', () => {
    expect(describeError(new HttpError(401, null, 'x'))).toMatchObject({ retryable: false });
    expect(describeError(new HttpError(429, null, 'x'))).toMatchObject({ retryable: true });
    expect(describeError(new HttpError(500, null, 'x'))).toMatchObject({ retryable: true });
    expect(describeError(new HttpError(400, 'invalid_request', 'x', 'Crop is too small'))).toEqual({
      message: 'Crop is too small',
      retryable: false,
    });
    expect(describeError(new PutError(500))).toMatchObject({ retryable: true });
    expect(describeError(new TypeError('Failed to fetch'))).toMatchObject({ retryable: true });
  });
});
