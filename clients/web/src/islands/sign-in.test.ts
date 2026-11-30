import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AuthController } from '../shell/auth';
import { BaldosaSignIn, type SignInServices } from './sign-in';

interface InitOptions {
  client_id: string;
  nonce: string;
  callback: (response: { credential?: string }) => void;
}

function fakeGis() {
  const inits: InitOptions[] = [];
  const gis = {
    initialize: vi.fn((o: InitOptions) => {
      inits.push(o);
    }),
    renderButton: vi.fn((parent: HTMLElement) => {
      parent.append(document.createElement('button'));
    }),
  };
  return { gis, inits };
}

async function settle(): Promise<void> {
  for (let i = 0; i < 10; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
}

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe('sign-in island', () => {
  it('passes a server nonce to GIS and fetches a fresh one after a failed attempt', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    const { gis, inits } = fakeGis();
    let n = 0;
    const signInNonce = vi.fn(() =>
      Promise.resolve({
        nonce: `server-nonce-${++n}`,
        expires_at: new Date(Date.now() + 600_000).toISOString(),
      }),
    );
    const signInWithGoogle = vi
      .fn<(token: string, nonce: string) => Promise<unknown>>()
      .mockRejectedValueOnce(new Error('401'))
      .mockResolvedValueOnce({ id: 'u1' });
    const services: SignInServices = {
      auth: { signInNonce, signInWithGoogle } as unknown as AuthController,
      googleClientId: 'web-id',
      devAuth: false,
      loadGis: () => Promise.resolve(gis),
    };
    const el = new BaldosaSignIn();
    el.node = {
      type: 'native',
      island: 'sign_in',
      props: { providers: ['google'] },
      fallback: { type: 'text', text: 'Update the app to sign in.' },
    } as unknown as BaldosaSignIn['node'];
    el.services = services;
    document.body.append(el);
    await settle();

    expect(inits).toHaveLength(1);
    expect(inits[0]?.nonce).toBe('server-nonce-1');
    expect(inits[0]?.client_id).toBe('web-id');

    // The first attempt fails: the spent nonce is replaced before the next click.
    inits[0]?.callback({ credential: 'jwt-1' });
    await settle();
    expect(signInWithGoogle).toHaveBeenNthCalledWith(1, 'jwt-1', 'server-nonce-1');
    expect(inits).toHaveLength(2);
    expect(inits[1]?.nonce).toBe('server-nonce-2');
    expect(el.querySelectorAll('.gis-button button')).toHaveLength(1);

    inits[1]?.callback({ credential: 'jwt-2' });
    await settle();
    expect(signInWithGoogle).toHaveBeenNthCalledWith(2, 'jwt-2', 'server-nonce-2');
    expect(signInNonce).toHaveBeenCalledTimes(2);
  });
});
