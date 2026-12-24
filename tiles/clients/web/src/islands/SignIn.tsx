/**
 * `sign_in` island (bui/docs/server-driven-ui.md §4.2, tiles/docs/auth.md §2): sends the visitor to the
 * platform sign-in page (`/v1/config` `auth.sign_in_url`, served by the identity service on the same
 * origin), which comes back to `return_to`: the page they were on.
 */
import { useState } from 'react';
import { BuiIcon } from '@ehsandar/bui';
import { Button } from '@ehsandar/bui/components/ui/button';

export interface SignInServices {
  /** `/v1/config` `auth.sign_in_url`, e.g. `/auth/login?app=tiles`. */
  readonly signInUrl: string;
  /** The browser path (with base and query) to come back to. */
  readonly returnTo: () => string;
  /** Leaves the page (injected for tests). */
  readonly navigate?: (url: string) => void;
}

/** `signInUrl` with `return_to` appended. */
export function signInHref(signInUrl: string, returnTo: string): string {
  const sep = signInUrl.includes('?') ? '&' : '?';
  return `${signInUrl}${sep}return_to=${encodeURIComponent(returnTo)}`;
}

export function makeSignIn(services: SignInServices) {
  return function SignIn() {
    const [leaving, setLeaving] = useState(false);
    const href = signInHref(services.signInUrl, services.returnTo());
    return (
      <div className="flex flex-col gap-3">
        <p className="text-sm text-muted-foreground">
          One baldosa.app account signs you in to Baldosa and our other apps.
        </p>
        <Button asChild>
          <a
            href={href}
            aria-busy={leaving}
            onClick={(e) => {
              e.preventDefault();
              if (leaving) return;
              setLeaving(true);
              (
                services.navigate ??
                ((url: string) => {
                  window.location.assign(url);
                })
              )(href);
            }}
          >
            <BuiIcon icon="sign_in" />
            Sign in
          </a>
        </Button>
      </div>
    );
  };
}
