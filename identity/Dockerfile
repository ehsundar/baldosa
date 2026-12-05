# syntax=docker/dockerfile:1
#
# Identity service image (binary `identity`). Build from this directory:
#
#   docker build -t identity:local identity/
#
# Queries are checked against the committed .sqlx cache (SQLX_OFFLINE=true); migrations and
# config/default.toml are compiled into the binary.

ARG RUST_IMAGE=rust:1-trixie
ARG RUNTIME_IMAGE=debian:trixie-slim

FROM ${RUST_IMAGE} AS build
WORKDIR /src
ENV SQLX_OFFLINE=true CARGO_TERM_COLOR=always CARGO_INCREMENTAL=0
COPY . ./
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    RUSTUP_TOOLCHAIN="${RUST_VERSION}" cargo build --release --locked --bin identity \
 && install -D -m 0755 target/release/identity /out/identity

FROM ${RUNTIME_IMAGE} AS base
# ca-certificates: TLS to Google. curl: the healthcheck.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10002 identity \
 && useradd --system --uid 10002 --gid identity --no-create-home --home-dir /nonexistent \
        --shell /usr/sbin/nologin identity
USER 10002:10002
EXPOSE 8081 8082
HEALTHCHECK --interval=15s --timeout=3s --start-period=20s --retries=3 \
    CMD ["curl", "-fsS", "-o", "/dev/null", "http://127.0.0.1:8081/readyz"]
ENTRYPOINT ["identity"]
CMD ["serve"]

# ---------------------------------------------------------------------------------------------------
# `--target prebuilt`: the CI deploy compiles the binary natively with a warm Rust cache and builds this
# target with a context that holds only `identity` (.github/workflows/deploy.yml). Not built otherwise.
FROM base AS prebuilt
COPY --chmod=0755 identity /usr/local/bin/identity

# ---------------------------------------------------------------------------------------------------
# Default target: compile inside Docker (local builds, just deploy-vm, bootstrap.sh).
FROM base AS runtime
COPY --from=build /out/identity /usr/local/bin/identity
