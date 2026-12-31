# syntax=docker/dockerfile:1
# TRCAA web edition for the Tiiny (linux/arm64). Build from the repository root:
#   docker build -f docker/tiiny/Dockerfile -t trcaa-web .
FROM node:22-bookworm-slim AS ui
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci --legacy-peer-deps --no-audit --no-fund
COPY index.html icon.png tsconfig.json tsconfig.node.json vite.config.ts tailwind.config.ts postcss.config.js ./
COPY src ./src
RUN npm run build:web

FROM rust:1.98-bookworm AS server
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev libsodium-dev pkg-config \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY src-tauri ./src-tauri
COPY docs ./docs
# Tauri embeds its frontend directory at compile time; the server serves the
# same files from disk.
COPY --from=ui /src/dist-web ./dist
# The cache mounts keep dependencies between builds; the binary is copied out
# because nothing under a mount is kept in the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/src-tauri/target \
    cargo build --manifest-path src-tauri/Cargo.toml --release --locked --features web --bin trcaa \
    && cp src-tauri/target/release/trcaa /trcaa-web

# Collectors for every target system, whatever this image itself runs on.
FROM debian:bookworm-slim AS velociraptor
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
COPY scripts/download-velociraptor.sh /download-velociraptor.sh
COPY src-tauri/resources/velociraptor /velociraptor
RUN bash /download-velociraptor.sh /velociraptor

FROM debian:bookworm-slim
# The image is arm64 only, so one pinned checksum is enough.
ARG KUBECTL_VERSION=v1.30.0
ARG KUBECTL_SHA256=669af0cf520757298ea60a8b6eb6b719ba443a9c7d35f36d3fb2fd7513e8c7d2
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl openssh-client libwebkit2gtk-4.1-0 libgtk-3-0 librsvg2-2 libsodium23 \
    && curl -fsSLo /usr/local/bin/kubectl "https://dl.k8s.io/release/${KUBECTL_VERSION}/bin/linux/arm64/kubectl" \
    && echo "${KUBECTL_SHA256}  /usr/local/bin/kubectl" | sha256sum -c - \
    && chmod 0755 /usr/local/bin/kubectl \
    && apt-get purge -y curl && apt-get autoremove -y && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --create-home --home-dir /data trcaa
COPY --from=server /trcaa-web /usr/local/bin/trcaa-web
COPY --from=ui /src/dist-web /usr/share/trcaa/web
COPY LICENSE /usr/share/doc/trcaa/LICENSE
COPY --from=velociraptor /velociraptor /usr/share/trcaa/velociraptor
ENV HOME=/data TRCAA_DATA_DIR=/data TRCAA_WEB_HOST=0.0.0.0 TRCAA_WEB_PORT=8080 TRCAA_WEB_DIST=/usr/share/trcaa/web TRCAA_VELOCIRAPTOR_DIR=/usr/share/trcaa/velociraptor
USER trcaa
VOLUME /data
EXPOSE 8080
CMD ["trcaa-web"]
