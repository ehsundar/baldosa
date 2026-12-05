import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { makeSignIn, signInHref } from './SignIn';

describe('sign-in island', () => {
  it('appends return_to to the platform sign-in URL', () => {
    expect(signInHref('/auth/login?app=baldosa', '/baldosa/@3,4?x=1')).toBe(
      '/auth/login?app=baldosa&return_to=%2Fbaldosa%2F%403%2C4%3Fx%3D1',
    );
    expect(signInHref('/auth/login', '/baldosa/')).toBe('/auth/login?return_to=%2Fbaldosa%2F');
  });

  it('sends the visitor to the platform sign-in page and back to where they were', async () => {
    const navigate = vi.fn();
    const SignIn = makeSignIn({
      signInUrl: '/auth/login?app=baldosa',
      returnTo: () => '/baldosa/me',
      navigate,
    });
    render(<SignIn />);
    const link = screen.getByRole('link', { name: 'Sign in' });
    expect(link.getAttribute('href')).toBe('/auth/login?app=baldosa&return_to=%2Fbaldosa%2Fme');
    await userEvent.click(link);
    await userEvent.click(link);
    expect(navigate).toHaveBeenCalledTimes(1);
    expect(navigate).toHaveBeenCalledWith('/auth/login?app=baldosa&return_to=%2Fbaldosa%2Fme');
  });
});
