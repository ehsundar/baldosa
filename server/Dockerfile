# syntax=docker/dockerfile:1
#
# Baldosa API image (binary `baldosa`). Build from the repository root:
#
#   docker build -f server/Dockerfile -t baldosa-api:local .      (or: just docker-build)
#
# Queries are checked against the committed server/.sqlx cache (SQLX_OFFLINE=true), so no database is
# needed at build time. Migrations and config/default.toml are compiled into the binary.

ARG RUST_IMAGE=rust:1-trixie
ARG RUNTIME_IMAGE=debian:trixie-slim

# ---------------------------------------------------------------------------------------------------
FROM ${RUST_IMAGE} AS build

WORKDIR /src/server
ENV SQLX_OFFLINE=true \
    CARGO_TERM_COLOR=always \
    CARGO_INCREMENTAL=0

COPY server/ ./

# server/rust-toolchain.toml asks for the `stable` channel; RUSTUP_TOOLCHAIN pins the build to the
# toolchain already in the base image instead of downloading another one.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/server/target,sharing=locked \
    RUSTUP_TOOLCHAIN="${RUST_VERSION}" cargo build --release --locked --bin baldosa \
 && install -D -m 0755 target/release/baldosa /out/baldosa

# ---------------------------------------------------------------------------------------------------
FROM ${RUNTIME_IMAGE} AS base

# ca-certificates: TLS to R2 and other HTTPS endpoints. curl: the container healthcheck (/readyz).
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 baldosa \
 && useradd --system --uid 10001 --gid baldosa --no-create-home --home-dir /nonexistent \
        --shell /usr/sbin/nologin baldosa

USER 10001:10001
EXPOSE 8080

HEALTHCHECK --interval=15s --timeout=3s --start-period=30s --retries=3 \
    CMD ["curl", "-fsS", "-o", "/dev/null", "http://127.0.0.1:8080/readyz"]

ENTRYPOINT ["baldosa"]
CMD ["serve"]

# ---------------------------------------------------------------------------------------------------
# `--target prebuilt`: the CI deploy compiles the binary natively with a warm Rust cache and builds this
# target with a context that holds only `baldosa` (.github/workflows/deploy.yml). Not built otherwise.
FROM base AS prebuilt
COPY --chmod=0755 baldosa /usr/local/bin/baldosa

# ---------------------------------------------------------------------------------------------------
# Default target: compile inside Docker (local builds, just deploy-vm, bootstrap.sh).
FROM base AS runtime
COPY --from=build /out/baldosa /usr/local/bin/baldosa
