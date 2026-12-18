/**
 * Who is signed in (tiles/docs/auth.md, identity/docs/identity.md). Signing in and out happens at the platform
 * identity service on the same origin; its session is an `HttpOnly` cookie the page cannot read, so
 * the shell asks `GET /v1/auth/session` at start-up. Tokens are never stored by the web client.
 */
import { HttpError, type ApiClient, type SessionUser } from '../api';

/** `undefined` while the first session check is pending. */
export type AuthState = SessionUser | null | undefined;

export class AuthController {
  private current: AuthState = undefined;
  private readonly listeners = new Set<(state: AuthState, previous: AuthState) => void>();

  /**
   * @param signOutUrl `POST` target that ends the platform session (`/v1/config` `auth.sign_out_url`).
   */
  constructor(
    private readonly api: ApiClient,
    private readonly signOutUrl: string,
    private readonly fetchFn: typeof fetch = window.fetch.bind(window),
  ) {}

  get user(): SessionUser | null {
    return this.current ?? null;
  }

  get state(): AuthState {
    return this.current;
  }

  get signedIn(): boolean {
    return this.current != null;
  }

  subscribe(fn: (state: AuthState, previous: AuthState) => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  /** Reads the current session; a network failure leaves the visitor signed out. */
  async refresh(): Promise<void> {
    try {
      this.set(await this.api.session());
    } catch (err) {
      console.warn('baldosa: session check failed', err);
      this.set(null);
    }
  }

  /** Ends this browser's platform session (every ehsandar.dev app on this browser). */
  async signOut(): Promise<void> {
    const res = await this.fetchFn(this.signOutUrl, {
      method: 'POST',
      credentials: 'include',
      headers: { Accept: 'application/json' },
    });
    if (!res.ok && res.status !== 401) {
      throw new HttpError(res.status, null, `POST ${this.signOutUrl}: ${res.status}`);
    }
    this.set(null);
  }

  set(state: SessionUser | null): void {
    const previous = this.current;
    this.current = state;
    if (previous !== undefined && (previous?.id ?? null) === (state?.id ?? null)) return;
    for (const fn of [...this.listeners]) fn(state, previous);
  }
}
