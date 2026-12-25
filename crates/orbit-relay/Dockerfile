# syntax=docker/dockerfile:1
#
# Orbit Relay image. Build from the REPOSITORY ROOT (the workspace manifest is
# needed even though only `orbit-relay` is compiled):
#
#   docker build -f crates/orbit-relay/Dockerfile -t orbit-relay:local .
#
# The relay speaks plain HTTP/WebSocket on :8787 and is meant to sit behind a
# TLS-terminating reverse proxy (Caddy, nginx, Traefik). See docs/REMOTE.md.

ARG RUST_VERSION=1
FROM rust:${RUST_VERSION}-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release -p orbit-relay \
    && install -Dm755 target/release/orbit-relay /out/orbit-relay

# Distroless: glibc + CA certs, no shell, runs as uid 65532 (nonroot).
FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /app
COPY --from=build /out/orbit-relay /app/orbit-relay
COPY crates/orbit-relay/web /app/web
ENV ORBIT_RELAY_BIND=0.0.0.0:8787 \
    ORBIT_RELAY_WEB_DIR=/app/web \
    RUST_LOG=orbit_relay=info
# Numeric uid:gid of the distroless nonroot user (same user, no name).
USER 65532:65532
EXPOSE 8787
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD ["/app/orbit-relay", "--healthcheck"]
ENTRYPOINT ["/app/orbit-relay"]
