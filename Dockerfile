# The builder is the official Rust image on Alpine, pinned by digest as well
# as by tag. Renovate moves the tag and the digest in one pull request.
#
# Alpine uses musl so the release binary links statically and the final
# runtime image can be `FROM scratch`.
FROM rust:1.100-alpine@sha256:8d0e82abfdf9a38071e07cabc5afba4ddbe077631a80e4e742a760c38beadc33 AS build

# aws-lc-rs (the rustls provider reqwest pulls) builds with cmake, make, and
# perl; musl-dev provides C headers needed by ring. ca-certificates ships a
# system trust store into scratch for outbound TLS if UKE_KUMA_URL uses https.
RUN apk add --no-cache ca-certificates cmake make musl-dev perl

WORKDIR /src

# Build dependencies in a cached layer using a stub main.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src \
 && printf 'fn main() {}' > src/main.rs \
 && cargo build --release --locked \
 && rm -rf src

COPY src ./src

ARG VERSION=dev
ARG COMMIT=none

# BuildKit preserves checkout mtimes on COPY, which can be older than the
# stub build artifacts above. Touch crate inputs so cargo always compiles the
# real application, then smoke-run the binary to prove the stub cannot ship.
# Copying only src/ avoids pulling in rust-toolchain.toml, which would make
# rustup download an unpinned compiler and discard the cached dependency layer.
RUN find src -type f -exec touch {} + \
 && cargo build --release --locked \
 && ./target/release/uptime-kuma-exporter 2>&1 | grep -q "UKE_KUMA_URL is not set"

FROM scratch

COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /src/target/release/uptime-kuma-exporter /uptime-kuma-exporter

ARG VERSION=dev
ARG COMMIT=none

LABEL org.opencontainers.image.title="uptime-kuma-exporter" \
      org.opencontainers.image.source="https://github.com/Yornik/uptime-kuma-exporter" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${COMMIT}"

USER 65532:65532

EXPOSE 9108
ENV UKE_LISTEN_ADDR=127.0.0.1:9108

ENTRYPOINT ["/uptime-kuma-exporter"]
