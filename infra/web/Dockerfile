# syntax=docker/dockerfile:1
#
# Baldosa web app image: the Vite build of clients/web served by unprivileged nginx on :8080, behind the
# platform gateway at https://ehsandar.dev/baldosa/ (served under that path; ADR-0017); Cloudflare's
# CDN caches the hashed assets (docs/09-infrastructure.md §1). Build from the repository root:
#
#   docker build -f infra/web/Dockerfile --build-arg VITE_API_BASE_URL=/baldosa/api .
#
# Context filter: infra/web/Dockerfile.dockerignore (clients/web, contracts/ and the nginx config only).

ARG NODE_IMAGE=node:24-alpine
ARG RUNTIME_IMAGE=nginxinc/nginx-unprivileged:1-alpine

# ---------------------------------------------------------------------------------------------------
FROM ${NODE_IMAGE} AS build

ARG VITE_API_BASE_URL=/baldosa/api
ENV VITE_API_BASE_URL=${VITE_API_BASE_URL} \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0

WORKDIR /src
# contracts/: the dev-only BUI gallery imports its fixtures, and tsc checks it.
COPY contracts/ ./contracts/
COPY clients/web/package.json clients/web/pnpm-lock.yaml clients/web/pnpm-workspace.yaml ./clients/web/
WORKDIR /src/clients/web
RUN corepack enable && pnpm install --frozen-lockfile
COPY clients/web/ ./
RUN pnpm build

# ---------------------------------------------------------------------------------------------------
FROM ${RUNTIME_IMAGE} AS runtime

COPY infra/web/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /src/clients/web/dist /usr/share/nginx/html/baldosa

EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD ["wget", "-q", "-O", "/dev/null", "http://127.0.0.1:8080/healthz"]
