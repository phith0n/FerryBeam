# syntax=docker/dockerfile:1
#
# iroh-relay image with per-client limits: the crates.io release plus
# iroh-relay-*-client-rate.patch. Build context = this directory
# (docker-compose.yml builds it). Laid out like the official
# n0computer/iroh-relay image: Alpine, binary at /iroh-relay.

ARG RUST_VERSION=1.100
ARG ALPINE_VERSION=3.25

# ---- build ------------------------------------------------------------------
FROM rust:${RUST_VERSION}-alpine AS build
RUN apk add --no-cache patch
WORKDIR /src

ADD --checksum=sha256:36c6094088fb626a7019c419a4fff6ee53d99aeab06146d3df173ec2c5e962aa \
    https://static.crates.io/crates/iroh-relay/iroh-relay-1.7.0.crate iroh-relay.crate
COPY iroh-relay-1.7.0-client-rate.patch client-rate.patch
RUN tar -xzf iroh-relay.crate --strip-components=1 \
    && patch -p1 --fuzz=0 <client-rate.patch

# The registry cache is shared with ../Dockerfile, and `locked` keeps the two
# compilations from running at the same time on a small host.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --release --locked --features server --bin iroh-relay

# ---- runtime ----------------------------------------------------------------
# relay/entrypoint.sh and relay/healthcheck.sh need a shell and BusyBox tools.
FROM alpine:${ALPINE_VERSION}
RUN apk add --no-cache ca-certificates
COPY --from=build /src/target/release/iroh-relay /iroh-relay
EXPOSE 80/tcp 443/tcp 7842/udp 9090/tcp
ENTRYPOINT ["/iroh-relay"]
