import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { makeSignIn, signInHref } from './SignIn';

describe('sign-in island', () => {
  it('appends return_to to the platform sign-in URL', () => {
    expect(signInHref('/auth/login?app=tiles', '/tiles/@3,4?x=1')).toBe(
      '/auth/login?app=tiles&return_to=%2Ftiles%2F%403%2C4%3Fx%3D1',
    );
    expect(signInHref('/auth/login', '/tiles/')).toBe('/auth/login?return_to=%2Ftiles%2F');
  });

  it('offers each way it knows, and leaves once', async () => {
    const navigate = vi.fn();
    const SignIn = makeSignIn({
      signInUrl: '/auth/login?app=tiles',
      returnTo: () => '/tiles/me',
      navigate,
    });
    render(<SignIn props={{ providers: ['google', 'email', 'carrier_pigeon'] }} />);
    expect(screen.getAllByRole('link').map((a) => a.textContent)).toEqual([
      'Continue with Google',
      'Email me a link',
    ]);
    await userEvent.click(screen.getByRole('link', { name: 'Email me a link' }));
    await userEvent.click(screen.getByRole('link', { name: 'Continue with Google' }));
    expect(navigate).toHaveBeenCalledTimes(1);
    expect(navigate).toHaveBeenCalledWith(
      '/auth/login?app=tiles&return_to=%2Ftiles%2Fme&method=email',
    );
  });
});
