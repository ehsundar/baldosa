# Landing

The personal landing page at `https://ehsandar.dev/`: plain static files, no build step. The deploy
workflow ships this directory (without this README) as the `landing` release to
`/srv/www/landing/current` (`platform/deploy.sh`). The gateway serves it at `/` once Finexito leaves the
apex (see the Finexito section of `platform/caddy/Caddyfile`).

Preview locally: `python3 -m http.server -d landing 3000`, then http://localhost:8000/ through the dev
gateway (`just infra-up`).
