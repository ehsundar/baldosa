# Landing

The personal landing page at `https://ehsandar.dev/`: plain static files, no build step. The deploy
workflow ships this directory (without this README) as the `landing` release to
`/srv/www/landing/current` (`platform/deploy.sh`). The gateway serves it for every path no app claims
(the last block of `platform/caddy/Caddyfile`). Add a link here when an app goes live.

Preview locally: `python3 -m http.server -d landing 3000`, then http://localhost:8000/ through the dev
gateway (`just infra-up`).
