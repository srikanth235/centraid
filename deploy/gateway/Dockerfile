# THE GATEWAY, AS ONE IMAGE (#1080). Build context: monorepo root.
#
#   docker build -f deploy/gateway/Dockerfile -t centraid-gateway .
#   docker run -d --name centraid-gateway --network host \
#     -v centraid-gateway:/var/lib/centraid centraid-gateway
#   docker logs centraid-gateway          # the first pairing QR, at first start
#   docker exec centraid-gateway centraid-gateway pair --data-dir /var/lib/centraid
#
# Host networking lets the phone reach the advertised LAN addresses. A
# bridged container needs UDP (-p 8443:8443/udp) and reachable --announce
# addresses. Keep the endpoint identity, catalog, journals and packs together
# on persistent storage at /var/lib/centraid.

FROM rust:1.94.1-slim-trixie@sha256:cf09adf8c3ebaba10779e5c23ff7fe4df4cccdab8a91f199b0c142c53fef3e1a AS build
WORKDIR /src

# `rusqlite` is built with `bundled`, so the SQLite amalgamation is compiled
# here, and `ring` builds its assembly: both need a C toolchain. SQLite's
# session feature generates its bindings with libclang and Clang's headers.
RUN apt-get update \
  && apt-get install -y --no-install-recommends \
    build-essential \
    ca-certificates \
    clang \
    libclang-dev \
    perl \
    pkg-config \
  && rm -rf /var/lib/apt/lists/*

# THE TOOLCHAIN PIN IS ASSERTED, NOT INSTALLED, for the sibling's reason: a
# mismatch fails loudly with both numbers instead of a rustup sync failing
# behind a proxy.
COPY rust-toolchain.toml /tmp/rust-toolchain.toml
RUN set -eu; \
  want="$(sed -n 's/^channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' /tmp/rust-toolchain.toml | head -1)"; \
  got="$(rustc --version | cut -d' ' -f2)"; \
  if [ "$want" != "$got" ]; then \
    echo "deploy/gateway/Dockerfile: the base image is rustc $got and rust-toolchain.toml pins $want. Bump the FROM line (and its digest) to match." >&2; \
    exit 1; \
  fi; \
  echo "toolchain $got matches rust-toolchain.toml"; \
  rm /tmp/rust-toolchain.toml

# The whole workspace is copied because cargo reads every member's manifest
# to resolve one. `crates/gateway` keeps its SQL beside its adapter and
# reaches nothing in `contracts/`; it is copied so a member that does still
# resolves.
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY contracts ./contracts
COPY buf.yaml buf.gen.yaml ./

# `--locked`: the image is the dependency graph the conformance suite passed
# against, never one resolved that morning.
RUN cargo build --locked --profile dist -p centraid-gateway --features server --bin centraid-gateway

# SYMBOLS ARE SPLIT, NOT DISCARDED (#1020): the image ships the stripped
# executable and the `.dwp` is kept beside it in the build stage for a release
# to publish.
RUN set -eu; \
  install -D target/dist/centraid-gateway /out/centraid-gateway; \
  cp target/dist/centraid-gateway.dwp /out/centraid-gateway.dwp; \
  objcopy --strip-debug /out/centraid-gateway; \
  ls -l /out

FROM debian:trixie-slim@sha256:d7e12182ce18b85b93007c1dedf31f2d29e01ccf3182cc4017c709b6259bc132 AS runtime

ARG VERSION=1.0.0-alpha.0
ARG REVISION=unknown
LABEL org.opencontainers.image.title="centraid-gateway" \
  org.opencontainers.image.description="The Centraid gateway, protocol 1: a blind store a phone backs its vault up to, directly (#1080)" \
  org.opencontainers.image.source="https://github.com/srikanth235/centraid" \
  org.opencontainers.image.url="https://github.com/srikanth235/centraid" \
  org.opencontainers.image.version="${VERSION}" \
  org.opencontainers.image.revision="${REVISION}" \
  org.opencontainers.image.licenses="SEE LICENSE IN REPOSITORY"

# Keep the volume owner stable across upgrades.
RUN groupadd --system --gid 10001 centraid \
  && useradd --system --uid 10001 --gid centraid --home-dir /var/lib/centraid --shell /usr/sbin/nologin centraid \
  && mkdir -p /var/lib/centraid \
  && chown centraid:centraid /var/lib/centraid \
  && chmod 0700 /var/lib/centraid

COPY --from=build /out/centraid-gateway /usr/local/bin/centraid-gateway

# AN UNPRIVILEGED USER, and the data directory is theirs: the container must
# not undo what the systemd unit's sandbox buys on a bare-metal install.
USER centraid
WORKDIR /var/lib/centraid

EXPOSE 8443/udp

HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 \
  CMD ["/usr/local/bin/centraid-gateway", "health", "--data-dir", "/var/lib/centraid"]

ENTRYPOINT ["/usr/local/bin/centraid-gateway"]
CMD ["serve", "--data-dir", "/var/lib/centraid", "--bind", "0.0.0.0:8443"]
