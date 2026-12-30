// Web sign-in (identity/docs/identity.md §4, ADR-0042): the browser is an OAuth client like any native
// app (authorisation code + PKCE), and its tokens live in localStorage, shared by every app on this
// origin. No cookies anywhere. Served as /auth/web.js to the pages that need it:
//
//   /auth/login   starts: remembers a PKCE verifier and a state, then goes to /auth/authorize
//   /auth/return  finishes: exchanges the code at /auth/token, stores the session, returns to the app
//   /auth/email   "Send it again" waits a little
//   /auth/email/open  the link of an email: goes on in the browser that asked for it, and nowhere else
//
// The apps read and refresh the same session: bui/web/src/protocol/session.ts. Keep the keys and the
// shape of what is stored in step with it.
'use strict';
(() => {
  const SESSION = 'baldosa.session';
  const PENDING = 'baldosa.sign_in.';
  const PENDING_MAX_MS = 60 * 60 * 1000;

  const el = document.getElementById('web-sign-in');
  if (!el) return;
  const redirectUri = `${location.origin}/auth/return`;

  const say = (text) => {
    el.textContent = text;
  };
  const parse = (text) => {
    try {
      return JSON.parse(text);
    } catch {
      return null;
    }
  };
  const base64url = (bytes) =>
    btoa(String.fromCharCode(...bytes))
      .replaceAll('+', '-')
      .replaceAll('/', '_')
      .replaceAll('=', '');
  const random = () => base64url(crypto.getRandomValues(new Uint8Array(32)));

  /** Forgets sign-ins that were started and never finished. */
  const prune = () => {
    for (const key of Object.keys(localStorage)) {
      if (!key.startsWith(PENDING)) continue;
      const at = parse(localStorage.getItem(key))?.at;
      if (!(Date.now() - at < PENDING_MAX_MS)) localStorage.removeItem(key);
    }
  };

  const start = async () => {
    const { app, returnTo, prompt, method } = el.dataset;
    if (prompt !== 'login' && parse(localStorage.getItem(SESSION))?.refresh_token) {
      // Signed in already. A session that turns out to be dead is removed by the app that finds out.
      location.replace(returnTo);
      return;
    }
    prune();
    const verifier = random();
    const state = random();
    localStorage.setItem(
      PENDING + state,
      JSON.stringify({ verifier, return_to: returnTo, at: Date.now() }),
    );
    const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(verifier));
    const query = new URLSearchParams({
      client_id: 'web',
      app,
      redirect_uri: redirectUri,
      response_type: 'code',
      state,
      code_challenge: base64url(new Uint8Array(digest)),
      code_challenge_method: 'S256',
      ...(method ? { method } : {}),
    });
    location.replace(`/auth/authorize?${query}`);
  };

  const finish = async () => {
    const query = new URLSearchParams(location.search);
    // The code is single use; keep it out of the history all the same.
    history.replaceState(null, '', location.pathname);
    const key = PENDING + (query.get('state') ?? '');
    const pending = parse(localStorage.getItem(key));
    localStorage.removeItem(key);
    if (!pending) {
      // Not started in this browser (or long ago): never sign in with someone else's code.
      say('This sign-in has expired. Go back to the app and try again.');
      return;
    }
    const code = query.get('code');
    if (!code) {
      location.replace(pending.return_to); // cancelled
      return;
    }
    const res = await fetch('/auth/token', {
      method: 'POST',
      body: new URLSearchParams({
        grant_type: 'authorization_code',
        client_id: 'web',
        code,
        redirect_uri: redirectUri,
        code_verifier: pending.verifier,
      }),
    });
    if (!res.ok) {
      say('This sign-in did not complete. Go back to the app and try again.');
      return;
    }
    const t = await res.json();
    localStorage.setItem(
      SESSION,
      JSON.stringify({
        access_token: t.access_token,
        refresh_token: t.refresh_token,
        expires_at: Date.now() + t.expires_in * 1000,
      }),
    );
    location.replace(pending.return_to);
  };

  /** The link of an email. Only the browser that asked can finish, so it need not ask again here. */
  const open = async () => {
    history.replaceState(null, '', location.pathname);
    if (localStorage.getItem(PENDING + el.dataset.state)) {
      document.querySelector('form').submit();
      return;
    }
    say(
      'Open this link in the browser where you started. Or go back there and type the code from the email.',
    );
  };

  const again = async () => {
    el.disabled = true;
    setTimeout(() => {
      el.disabled = false;
    }, Number(el.dataset.wait) * 1000);
  };

  const steps = { start, return: finish, open, again };
  steps[el.dataset.step]().catch(() => {
    say('Something went wrong while signing in. Check your connection and try again.');
  });
})();
