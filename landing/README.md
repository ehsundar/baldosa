# Landing

`https://baldosa.app/` opens the wall (a redirect to `/tiles/` in the Caddyfile). This is the page behind the wall's logo, with
every app and, for people without a session, *Sign in*: `https://baldosa.app/apps/` (`apps/index.html`), plain static files, no build step. The deploy
workflow ships this directory (without this README) as the `landing` release to
`/srv/www/landing/current` (`platform/deploy.sh`). The gateway serves it for every path no app claims
(the last block of `platform/caddy/Caddyfile`). Add a link here when an app goes live.

It also holds what makes the whole site one installable web app, linked from every app's `index.html`:
`manifest.webmanifest` (scope `/`, start `/tiles/`, shortcuts to the apps), `favicon.ico` and `icons/`. `sw.js` is the site's one service worker: it shows `offline.html`
when a page cannot be reached and keeps nothing else, so there are no old versions to get rid of. The apps page has *Install the app*:
the browser's own question where there is one, and how to do it on an iPhone. `icons/start/` are the pictures an iPhone shows while the
installed app opens, for the common iPhones held upright (the symbol on night; others open on white). `fonts/` holds the two
brand fonts (Latin only, SIL Open Font License) for the pages without a build: this one and the sign-in pages. The icons and the logo are copies of
the brand's files in [`docs/baldosa-logo/`](../docs/baldosa-logo/README.md): change them there and copy them here. The SVGs in
`icons/app/` differ in one thing, round corners (`rx="27"` on the first `rect`), because browser tabs do not cut them.

Preview locally: `python3 -m http.server -d landing 3000`, then http://localhost:8000/apps/ through the dev
gateway (`just infra-up`).
