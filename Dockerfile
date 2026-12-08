# syntax=docker/dockerfile:1
# memeity: one image, one volume at /data (PLAN.md §7). Runs fully offline.

# --- web: the SvelteKit SPA ----------------------------------------------------------
FROM node:22-trixie-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY docs/openapi.json /src/docs/openapi.json
COPY web/ ./
RUN npm run build

# --- server: the Rust binary ---------------------------------------------------------
FROM rust:1.99-slim-trixie AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY server/ server/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p memeity-server \
    && cp target/release/memeity-server /memeity-server

# --- runtime ---------------------------------------------------------------------------
FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /data memeity \
    && mkdir -p /data && chown memeity /data
COPY --from=server /memeity-server /app/memeity-server
COPY --from=web /src/web/build /app/web
COPY assets/fonts /app/fonts
ENV MEMEITY_DATA=/data \
    MEMEITY_WEB=/app/web \
    PORT=8080 \
    RUST_LOG=info,tower_http=warn
USER memeity
VOLUME /data
EXPOSE 8080
CMD ["/app/memeity-server"]
