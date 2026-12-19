# syntax=docker/dockerfile:1
#
# ferrybeam-server image. Build context = repository root:
#
#   docker build -f deploy/Dockerfile -t ferrybeam-server .
#
# (docker-compose.yml does this for you.) The repository root needs a
# .dockerignore that keeps target/, app/ and secrets out of the context; see
# deploy/README.md.

ARG RUST_VERSION=1.100

# ---- build ------------------------------------------------------------------
FROM rust:${RUST_VERSION}-slim-trixie AS build
WORKDIR /src

# The workspace is `crates/*`, so every member's manifest must be present for
# cargo to resolve it, even though only ferrybeam-server is built.
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

# gcc (bundled SQLite, ring) ships with the rust:slim image; no OpenSSL needed.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked -p ferrybeam-server \
    && install -D -m 0755 target/release/ferrybeam-server /out/ferrybeam-server \
    && mkdir -p /out/data

# ---- runtime ----------------------------------------------------------------
# glibc + libgcc only, no shell, runs as uid/gid 65532 ("nonroot"). Root
# certificates are compiled into the binary, so no CA bundle is needed.
FROM gcr.io/distroless/cc-debian13:nonroot

COPY --from=build /out/ferrybeam-server /usr/local/bin/ferrybeam-server
# Owned by the runtime user so that a fresh named volume mounted here is
# writable (Docker copies the ownership into an empty volume).
COPY --from=build --chown=65532:65532 /out/data /data

# Container defaults; every key can still be overridden by FERRYBEAM__* or a
# config file (FERRYBEAM_CONFIG / --config).
ENV FERRYBEAM__SERVER__LISTEN=0.0.0.0:8080 \
    FERRYBEAM__SERVER__INTERNAL_LISTEN=0.0.0.0:8081 \
    FERRYBEAM__SERVER__DATABASE=/data/ferrybeam.sqlite

USER 65532:65532
VOLUME ["/data"]
# 8080: public API (/healthz, /v1/*), put a TLS reverse proxy in front.
# 8081: /internal/relay-auth for iroh-relay only; never publish it.
EXPOSE 8080 8081
STOPSIGNAL SIGTERM

# Probes /healthz on the configured listen address (0.0.0.0 -> 127.0.0.1).
HEALTHCHECK --interval=15s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/ferrybeam-server", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/ferrybeam-server"]
