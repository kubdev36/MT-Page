# syntax=docker/dockerfile:1
# Images of the API and the worker, built from the root of the repo:
#   docker build -f backend/Dockerfile --target api    -t mtm-api .
#   docker build -f backend/Dockerfile --target worker -t mtm-worker .
# Both binaries come from one build stage, so building the second image reuses the first.

# Same version as rust-toolchain.toml.
FROM rust:1.100.1-bookworm AS build
WORKDIR /app
# The queries were checked against the schema when backend/.sqlx was written: no database is needed to build.
ENV SQLX_OFFLINE=true
COPY backend/ ./
# Cargo's downloads and the target folder stay in BuildKit caches between builds; the binaries are copied out
# of them, since a cache is not part of the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked --bin mtm-api --bin mtm-worker \
    && mkdir /out && cp target/release/mtm-api target/release/mtm-worker /out/

FROM debian:bookworm-slim AS runtime
# ca-certificates: https to Zalo and S3. curl: the health checks of docker compose.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home mtm
ENV RUST_LOG=info

# HTTP and WebSocket. Also `mtm-api migrate` and `mtm-api staff ...` (docker compose run --rm api mtm-api ...).
FROM runtime AS api
COPY --from=build /out/mtm-api /usr/local/bin/mtm-api
USER mtm
ENV API_BIND=0.0.0.0:3001
EXPOSE 3001
HEALTHCHECK --interval=10s --timeout=3s --start-period=10s CMD curl -fsS http://127.0.0.1:3001/health/live || exit 1
CMD ["mtm-api"]

# Queue, replies, downloads. ffmpeg turns Zalo's AMR voice messages into MP3.
FROM runtime AS worker
RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/mtm-worker /usr/local/bin/mtm-worker
USER mtm
CMD ["mtm-worker"]
