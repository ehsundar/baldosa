import { afterEach, describe, expect, it, vi } from 'vitest';
import { BaldosaSignIn, signInHref, type SignInServices } from './sign-in';

async function settle(): Promise<void> {
  for (let i = 0; i < 5; i++) await Promise.resolve();
}

afterEach(() => {
  document.body.replaceChildren();
});

describe('sign-in island', () => {
  it('appends return_to to the platform sign-in URL', () => {
    expect(signInHref('/auth/login?app=baldosa', '/baldosa/@3,4?x=1')).toBe(
      '/auth/login?app=baldosa&return_to=%2Fbaldosa%2F%403%2C4%3Fx%3D1',
    );
    expect(signInHref('/auth/login', '/baldosa/')).toBe('/auth/login?return_to=%2Fbaldosa%2F');
  });

  it('sends the visitor to the platform sign-in page and back to where they were', async () => {
    const navigate = vi.fn();
    const services: SignInServices = {
      signInUrl: '/auth/login?app=baldosa',
      returnTo: () => '/baldosa/me',
      navigate,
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
    await el.updateComplete;

    const link = el.querySelector('a');
    expect(link?.getAttribute('href')).toBe('/auth/login?app=baldosa&return_to=%2Fbaldosa%2Fme');
    link?.click();
    link?.click();
    await settle();
    expect(navigate).toHaveBeenCalledTimes(1);
    expect(navigate).toHaveBeenCalledWith('/auth/login?app=baldosa&return_to=%2Fbaldosa%2Fme');
  });
});
