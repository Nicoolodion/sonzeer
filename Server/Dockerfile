# syntax=docker/dockerfile:1
FROM rust:1.90-bookworm AS builder

WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
RUN cargo build --release --locked

FROM debian:bookworm-slim

ENV DEBIAN_FRONTEND=noninteractive \
    SONZEER_DATA_DIR=/data

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        ffmpeg \
        flac \
        libchromaprint-tools \
        python3 \
        python3-pip \
    && pip install --no-cache-dir --break-system-packages yt-dlp \
    && rm -rf /var/lib/apt/lists/*

RUN useradd --uid 1000 --create-home --shell /usr/sbin/nologin sonzeer \
    && mkdir -p /data \
    && chown -R sonzeer:sonzeer /data

COPY --from=builder /build/target/release/sonzeer /usr/local/bin/sonzeer

USER 1000:1000
WORKDIR /data

EXPOSE 8080

HEALTHCHECK --interval=20s --timeout=5s --start-period=20s --retries=5 \
    CMD curl -fsS http://127.0.0.1:8080/health/live || exit 1

ENTRYPOINT ["sonzeer"]
CMD ["serve"]
