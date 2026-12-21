# syntax=docker/dockerfile:1
#
# Oxydeck image: a static musl binary on distroless/static (no shell, no package manager, non-root).
#
#   docker build --build-arg OXYDECK_VERSION=$(git describe --tags --exact-match) \
#     --build-arg REVISION=$(git rev-parse --short HEAD) -t ghcr.io/l0rd-be/oxydeck .
#
# Multi-arch without emulation: the build stage runs on the builder's own platform and cross-compiles with
# cargo-zigbuild for the target one (--platform linux/amd64,linux/arm64).
#
# Base images are pinned by digest, written in the FROM lines so that Dependabot can bump tag and digest together.

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5 AS distroless


# ---------------------------------------------------------------- build
# The workflows in .github/workflows read their Rust version from the tag of this image.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.100.0-alpine3.24@sha256:8d0e82abfdf9a38071e07cabc5afba4ddbe077631a80e4e742a760c38beadc33 AS build
# zig: cross linker with its own musl; cmake, make, perl, clang: aws-lc (rustls' crypto) and the bundled SQLite.
# No package versions: Alpine keeps only the latest of each, so a pin breaks the build at its next update.
# The digest of the image above already fixes the Alpine release.
# hadolint ignore=DL3018
RUN apk add --no-cache musl-dev cmake make perl clang zig \
 && cargo install --locked cargo-zigbuild@0.25.1
ARG TARGETARCH
RUN case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-musl ;; \
      arm64) echo aarch64-unknown-linux-musl ;; \
      *) echo "unsupported TARGETARCH: $TARGETARCH" >&2; exit 1 ;; \
    esac > /rust-target \
 && rustup target add "$(cat /rust-target)"
WORKDIR /src

# Dependencies first, with empty sources: this layer is reused as long as Cargo.toml and Cargo.lock do not change.
# Warnings off for this step only: with an empty main, cargo reports nine dependencies as unused, which they are not.
COPY Cargo.toml Cargo.lock build.rs ./
RUN mkdir src examples \
 && echo 'fn main() {}' > src/main.rs \
 && echo 'fn main() {}' > examples/mock.rs \
 && T=$(cat /rust-target) \
 && CARGO_BUILD_WARNINGS=allow cargo zigbuild --release --locked --target "$T" \
 && rm -rf src examples "target/$T/release/"oxydeck* "target/$T/release/deps/"oxydeck* \
           "target/$T/release/build/"oxydeck-* "target/$T/release/.fingerprint/"oxydeck-*

COPY src src
COPY templates templates
COPY assets assets
COPY examples examples
# The version shown in the app: the Git tag, with or without "v". Empty: "0.1.0-dev" (the build has no .git).
ARG OXYDECK_VERSION=""
ENV OXYDECK_VERSION=${OXYDECK_VERSION}
RUN T=$(cat /rust-target) \
 && cargo zigbuild --release --locked --target "$T" \
 && install -D -m 0755 "target/$T/release/oxydeck" /out/oxydeck \
 && mkdir -p /out/data

# ---------------------------------------------------------------- the bare binary, for release archives
#   docker buildx build --platform linux/arm64 --target binary --output type=local,dest=dist .
FROM scratch AS binary
COPY --from=build /out/oxydeck /oxydeck

# ---------------------------------------------------------------- demo only: fake SABnzbd and qBittorrent
FROM build AS mock-build
RUN T=$(cat /rust-target) \
 && cargo zigbuild --release --locked --target "$T" --example mock \
 && install -D -m 0755 "target/$T/release/examples/mock" /out/oxydeck-mock

FROM distroless AS mock
COPY --from=mock-build /out/oxydeck-mock /oxydeck-mock
USER 65532:65532
ENTRYPOINT ["/oxydeck-mock"]

# ---------------------------------------------------------------- runtime (default target)
FROM distroless
ARG OXYDECK_VERSION=""
ARG REVISION=""
ARG CREATED=""
LABEL org.opencontainers.image.title="Oxydeck" \
      org.opencontainers.image.description="Dashboard for SABnzbd and qBittorrent" \
      org.opencontainers.image.version="${OXYDECK_VERSION}" \
      org.opencontainers.image.revision="${REVISION}" \
      org.opencontainers.image.created="${CREATED}" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/l0rd-be/Oxydeck" \
      org.opencontainers.image.url="https://github.com/l0rd-be/Oxydeck" \
      org.opencontainers.image.base.name="gcr.io/distroless/static-debian13:nonroot"

# distroless "nonroot" is 65532:65532; it already ships CA certificates, tzdata and /etc/passwd.
COPY --from=build --chown=0:0 /out/oxydeck /oxydeck
COPY --from=build --chown=65532:65532 /out/data /data
USER 65532:65532
# SQLite falls back to the working directory for its temporary files: the only writable place.
WORKDIR /data
ENV OXYDECK_LISTEN=0.0.0.0:8080 \
    OXYDECK_DATA_DIR=/data
VOLUME ["/data"]
EXPOSE 8080
# No shell or curl here: the binary asks its own /healthz. Kubernetes ignores this and uses the chart's probes.
# Podman keeps it only with `--format docker`.
HEALTHCHECK --interval=30s --timeout=6s --start-period=20s --retries=3 CMD ["/oxydeck", "healthcheck"]
# Oxydeck stops cleanly on SIGTERM, the default stop signal.
ENTRYPOINT ["/oxydeck"]
