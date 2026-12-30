/**
 * `sign_in` island (bui/docs/server-driven-ui.md §4.2, tiles/docs/auth.md §2): sends the visitor to the
 * platform sign-in page (`/v1/config` `auth.sign_in_url`, served by the identity service on the same
 * origin), straight to the way they picked, which comes back to `return_to`: the page they were on.
 */
import { useState, type ReactNode } from 'react';
import { BuiIcon, type IslandProps } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';
import { GoogleMark } from './GoogleMark';

export interface SignInProps {
  /** In order; the ones this app does not know are left out. */
  readonly providers?: readonly string[];
}

export interface SignInServices {
  /** `/v1/config` `auth.sign_in_url`, e.g. `/auth/login?app=tiles`. */
  readonly signInUrl: string;
  /** The browser path (with base and query) to come back to. */
  readonly returnTo: () => string;
  /** Leaves the page (injected for tests). */
  readonly navigate?: (url: string) => void;
}

/** `signInUrl` with `return_to` (and one way of signing in) appended. */
export function signInHref(signInUrl: string, returnTo: string, method?: string): string {
  const sep = signInUrl.includes('?') ? '&' : '?';
  const way = method === undefined ? '' : `&method=${encodeURIComponent(method)}`;
  return `${signInUrl}${sep}return_to=${encodeURIComponent(returnTo)}${way}`;
}

/** The ways this app can draw, by provider; others are left out. */
const WAYS: Readonly<Record<string, { label: string; mark: ReactNode }>> = {
  google: { label: 'Continue with Google', mark: <GoogleMark /> },
  email: { label: 'Email me a link', mark: <BuiIcon icon="mail" /> },
};

export function makeSignIn(services: SignInServices) {
  return function SignIn({ props }: Pick<IslandProps<SignInProps>, 'props'>) {
    const [leaving, setLeaving] = useState<string | null>(null);
    const known = (props.providers ?? []).filter((p) => Object.hasOwn(WAYS, p));
    return (
      <div className="flex flex-col gap-3">
        {(known.length ? known : ['google']).map((provider, i) => {
          const way = WAYS[provider];
          const href = signInHref(services.signInUrl, services.returnTo(), provider);
          return (
            <Button key={provider} asChild size="lg" variant={i === 0 ? 'default' : 'secondary'}>
              <a
                href={href}
                aria-busy={leaving === provider}
                onClick={(e) => {
                  e.preventDefault();
                  if (leaving !== null) return;
                  setLeaving(provider);
                  (
                    services.navigate ??
                    ((url: string) => {
                      window.location.assign(url);
                    })
                  )(href);
                }}
              >
                {way?.mark}
                {way?.label}
              </a>
            </Button>
          );
        })}
      </div>
    );
  };
}
