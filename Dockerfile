# A plain `docker build .` makes the whole of it: the server, with the dashboard
# at the same address. `--target server` leaves the dashboard out, for a
# deployment whose web server has it (deploy/).

# Stage 1: build
# The repo's pinned Rust (rust-toolchain.toml, 1.99.1): the image builds with
# the same compiler as every local build and test run. rust:1.99.1-slim is
# Debian trixie (glibc 2.41), the runtime stage's release.
FROM rust:1.99.1-slim AS builder
WORKDIR /build
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config libssl-dev ca-certificates wget && rm -rf /var/lib/apt/lists/*
# How SQLite is built stands in there.
COPY .cargo/config.toml .cargo/
COPY litegen-core/Cargo.toml litegen-core/Cargo.lock litegen-core/
COPY packages/3d-converter/Cargo.toml packages/3d-converter/
COPY packages/3d-converter/mesh packages/3d-converter/mesh
COPY litegen-core/src/mesh litegen-core/src/mesh
WORKDIR /build/litegen-core
# The libraries first, the 3D one among them, against an empty litegen: they are
# most of the work and change seldom, so a change of litegen's own code doesn't
# compile them again.
RUN echo 'fn main() {}' > src/main.rs && touch src/lib.rs && cargo build --locked --release --bin litegen && rm src/main.rs src/lib.rs
COPY models /build/models
COPY litegen-core/build.rs* ./
COPY litegen-core/migrations migrations
COPY litegen-core/src src
# --locked, like every cargo step in CI: the image gets exactly Cargo.lock's
# versions, and a lock that no longer matches Cargo.toml fails the build
# instead of being re-resolved inside the image. The touch: what was copied may
# be older than the empty program, and cargo would keep that.
# Four jobs at most: litegen is one large crate, and with one for each of many
# processors the compiler wants more than 6 GB, which a Docker machine of 8 GB
# doesn't have. With four it takes 4.6 GB, and no longer.
# LITEGEN_COMMIT is what `litegen --version` says beside the version.
ARG LITEGEN_COMMIT=
RUN touch src/main.rs src/lib.rs && jobs=$(nproc) && cargo build --locked --release --bin litegen --jobs $((jobs < 4 ? jobs : 4))

# Stage 2: runtime
# Must match the builder's Debian release (trixie) so glibc versions line up —
# a bookworm runtime (glibc 2.36) can't run a binary built on trixie (glibc 2.41).
FROM debian:trixie-slim AS server
LABEL org.opencontainers.image.title="LiteGen" \
      org.opencontainers.image.description="One API for image, video and 3D generation, with a dashboard" \
      org.opencontainers.image.source="https://github.com/visgotti/litegen" \
      org.opencontainers.image.licenses="MIT"
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates sqlite3 wget && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /build/litegen-core/target/release/litegen /app/litegen
COPY models /app/models
# /app/data holds what litegen keeps: its SQLite database (/app/data/litegen.db,
# the default when no setting names a database) and the kept results (meshes,
# videos, images, published references) under /app/data/assets. The
# unprivileged user below owns it, and it is a volume, so both outlive the
# container. litegen refuses to start when it cannot write there.
RUN mkdir -p /app/data/assets && chown -R 1000:1000 /app/data
VOLUME ["/app/data"]
# The image sets none of litegen's own settings, so nothing here outranks a
# config file: environment variables (-e) beat a mounted /app/litegen.yaml (or
# the file --config or LITEGEN_CONFIG_FILE_PATH names), which beats the
# built-in defaults (0.0.0.0, port 4000, /app/data/litegen.db, /app/data/assets).
ENV LITEGEN_MODELS_DIR=/app/models
# Set LITEGEN__SERVER__PUBLIC_BASE_URL to the origin clients reach this
# container on (e.g. https://api.example.com). 3D asset URLs are minted
# absolute from it; the default derives from the bind host, which inside a
# container is the unreachable 0.0.0.0 (loopback after the fallback).
# ENV LITEGEN__SERVER__PUBLIC_BASE_URL=https://api.example.com
EXPOSE 4000
# A port that only a config file sets is unknown here: give such a container a
# health check of its own (docker run --health-cmd).
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --retries=3 \
    CMD wget -qO- "http://127.0.0.1:${LITEGEN__SERVER__PORT:-4000}/health/live" || exit 1
USER 1000:1000
ENTRYPOINT ["/app/litegen"]

# The dashboard, and what it is made of: the SDK, built, and the 3D viewer,
# whose source it compiles. CI's Node (.github/workflows/ci.yml, NODE_VERSION).
# What is installed changes rarely, so it is a layer of its own.
#
# Behind a company's proxy that signs what comes from outside itself, npm stops
# at UNABLE_TO_GET_ISSUER_CERT_LOCALLY. Give it the company's certificate:
#   docker build --secret id=ca,src=company-ca.pem .
#   LITEGEN_BUILD_CA=company-ca.pem docker compose up -d --build
FROM node:26-slim AS dashboard
RUN printf '%s\n' '#!/bin/sh' 'if [ -s /run/secrets/ca ]; then export NODE_EXTRA_CA_CERTS=/run/secrets/ca; fi' \
    'exec npm ci --no-audit --no-fund' > /usr/local/bin/install-packages && chmod +x /usr/local/bin/install-packages
WORKDIR /build
COPY sdks/typescript/package.json sdks/typescript/package-lock.json sdks/typescript/
RUN --mount=type=secret,id=ca cd sdks/typescript && install-packages
COPY packages/3d-viewer/package.json packages/3d-viewer/
COPY dashboard/package.json dashboard/package-lock.json dashboard/
RUN --mount=type=secret,id=ca cd dashboard && install-packages
COPY sdks/typescript sdks/typescript
RUN cd sdks/typescript && npm run build
COPY packages/3d-viewer packages/3d-viewer
COPY dashboard dashboard
# The types are CI's to check. The API's address is the server's own, which it
# tells the page (LITEGEN_DASHBOARD_DIR, docs/configuration.md).
RUN cd dashboard && npx vite build

FROM server
COPY --from=dashboard /build/dashboard/dist /app/dashboard
ENV LITEGEN_DASHBOARD_DIR=/app/dashboard
