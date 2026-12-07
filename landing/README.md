# Landing

The personal landing page at `https://ehsandar.dev/`: plain static files, no build step. The deploy
workflow ships this directory (without this README) as the `landing` release to
`/srv/www/landing/current` (`platform/deploy.sh`). The gateway serves it for every path no app claims
(the last block of `platform/caddy/Caddyfile`). Add a link here when an app goes live.

It also holds what makes the whole site one installable web app, linked from every app's `index.html`:
`manifest.webmanifest` (scope `/`, start `/`, shortcuts to the apps), `favicon.ico` and `icons/`. The PNG
and ICO icons are drawn by `icons/generate.py` from the same geometry as `icons/icon.svg`:
`python3 -I landing/icons/generate.py` after changing it (no dependencies; not shipped).

Preview locally: `python3 -m http.server -d landing 3000`, then http://localhost:8000/ through the dev
gateway (`just infra-up`).
