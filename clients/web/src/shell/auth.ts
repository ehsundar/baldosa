/**
 * Who is signed in (docs/07-auth.md). The session is an `HttpOnly` cookie the page cannot read, so the
 * shell asks `GET /v1/auth/session` at start-up and updates the state on sign-in and sign-out. Tokens
 * are never stored by the web client.
 */
import type { ApiClient, SessionUser, SignInNonce } from '../bui/api';

/** `undefined` while the first session check is pending. */
export type AuthState = SessionUser | null | undefined;

export class AuthController {
  private current: AuthState = undefined;
  private readonly listeners = new Set<(state: AuthState, previous: AuthState) => void>();

  constructor(private readonly api: ApiClient) {}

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

  /** A fresh single-use nonce for Google sign-in. */
  signInNonce(): Promise<SignInNonce> {
    return this.api.signInNonce();
  }

  async signInWithGoogle(idToken: string, nonce: string): Promise<SessionUser> {
    const user = await this.api.signInWithGoogle(idToken, nonce);
    this.set(user);
    return user;
  }

  async signInDev(email: string, displayName: string): Promise<SessionUser> {
    const user = await this.api.signInDev(email, displayName);
    this.set(user);
    return user;
  }

  async signOut(): Promise<void> {
    await this.api.signOut();
    this.set(null);
  }

  set(state: SessionUser | null): void {
    const previous = this.current;
    this.current = state;
    if (previous !== undefined && (previous?.id ?? null) === (state?.id ?? null)) return;
    for (const fn of [...this.listeners]) fn(state, previous);
  }
}
