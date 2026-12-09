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

# --- models: OCR models, checked against scripts/models.sha256 ------------------------
FROM scratch AS models
ARG OCR_MODELS=https://github.com/GreatV/oar-ocr/releases/download/v0.7.0
ADD --chmod=644 --checksum=sha256:d73e0058b7a8086bbd57f3d10b8bcd4ff95363f67e06e2762b5e814fe9c9410e $OCR_MODELS/pp-ocrv6_small_det.onnx /models/
ADD --chmod=644 --checksum=sha256:5435fd747c9e0efe15a96d0b378d5bd157e9492ed8fd80edf08f30d02fa24634 $OCR_MODELS/pp-ocrv6_small_rec.onnx /models/
ADD --chmod=644 --checksum=sha256:b5f2bfe2bdd9448429e3e82b51c789775d9b42f2403d082b00662eb77e401c5d $OCR_MODELS/ppocrv6_dict.txt /models/

# --- server: the Rust binary ---------------------------------------------------------
FROM rust:1.99-slim-trixie AS server
# ort-sys downloads ONNX Runtime at build time and links it statically (docs/spikes.md);
# it needs the C++ standard library (g++) to link.
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev g++ \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY server/ server/
# Served as /llms.txt (compiled into the binary).
COPY docs/agents.md docs/agents.md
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
COPY --from=models /models /app/models
ENV MEMEITY_DATA=/data \
    MEMEITY_WEB=/app/web \
    MEMEITY_MODELS=/app/models \
    MEMEITY_FONTS=/app/fonts \
    PORT=8080 \
    RUST_LOG=info,tower_http=warn,ort=warn
USER memeity
VOLUME /data
EXPOSE 8080
CMD ["/app/memeity-server"]
