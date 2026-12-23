# syntax=docker/dockerfile:1

FROM rust:1.99-slim-trixie AS rust
WORKDIR /otonari

# The web app is the same for every processor.
FROM --platform=$BUILDPLATFORM rust:1.99-slim-trixie AS web
ARG BUILDARCH
ARG TRUNK=0.22.3
ADD --checksum=sha256:755255661b7742c87dcf7f966d71c5b0b36cc45ab937305f3a5d297c46f5e797 \
  https://github.com/trunk-rs/trunk/releases/download/v${TRUNK}/trunk-x86_64-unknown-linux-gnu.tar.gz /tools/amd64.tar.gz
ADD --checksum=sha256:daa2bc863f4efd682f0b7497f7e2f798072e36d76a127993b5a8c37eba6fb67f \
  https://github.com/trunk-rs/trunk/releases/download/v${TRUNK}/trunk-aarch64-unknown-linux-gnu.tar.gz /tools/arm64.tar.gz
RUN apt-get update && apt-get install -y --no-install-recommends brotli ca-certificates \
  && tar -xzf /tools/${BUILDARCH}.tar.gz -C /usr/local/bin trunk \
  && rustup target add wasm32-unknown-unknown
WORKDIR /otonari
COPY . .
# Builds that run at the same time cannot share downloads: cargo locks them outside of the cache.
RUN --mount=type=cache,id=otonari-web-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=otonari-web,target=/otonari/target \
    cd crates/otonari-web && trunk build --release --dist /web

FROM rust AS server
ARG TARGETARCH
RUN apt-get update && apt-get install -y --no-install-recommends cmake g++ make
COPY . .
RUN --mount=type=cache,id=otonari-server-registry-${TARGETARCH},target=/usr/local/cargo/registry \
    --mount=type=cache,id=otonari-server-${TARGETARCH},target=/otonari/target \
    cargo build --release --locked -p otonari-server \
  && cp target/release/otonari-server /otonari-server \
  && mkdir /empty

FROM gcr.io/distroless/cc-debian13:nonroot
LABEL org.opencontainers.image.title="Otonari" \
  org.opencontainers.image.description="Music from Spotify, in every room" \
  org.opencontainers.image.source="https://github.com/samuelba/otonari" \
  org.opencontainers.image.licenses="MIT"
COPY --from=server /otonari-server /usr/local/bin/otonari-server
COPY --from=web /web /web
COPY --from=server --chown=65532:65532 --chmod=700 /empty /data
ENV OTONARI_LISTEN=0.0.0.0:4700 OTONARI_WEB=/web OTONARI_DATA=/data
VOLUME /data
EXPOSE 4700 4701
HEALTHCHECK --interval=30s --timeout=6s --start-period=10s CMD ["/usr/local/bin/otonari-server", "--health"]
ENTRYPOINT ["/usr/local/bin/otonari-server"]
