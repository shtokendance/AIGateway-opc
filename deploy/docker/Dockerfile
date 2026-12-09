# syntax=docker/dockerfile:1.7
ARG RUST_IMAGE=registry.cidc-rp-12.joint.cmecloud.cn/blsh/rust:1.90-bookworm
ARG DEBIAN_IMAGE=registry.cidc-rp-12.joint.cmecloud.cn/blsh/debian:12-slim

FROM ${RUST_IMAGE} AS builder

# Optional mainland-China mirror acceleration (leave empty for upstream defaults)
ARG APT_MIRROR=
ARG CARGO_MIRROR=

RUN if [ -n "${APT_MIRROR}" ]; then \
      sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" \
        /etc/apt/sources.list.d/debian.sources 2>/dev/null || true; \
    fi \
    && apt-get update \
    && apt-get install -y --no-install-recommends cmake pkg-config \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
RUN if [ -n "${CARGO_MIRROR}" ]; then \
      mkdir -p "${CARGO_HOME:-/usr/local/cargo}" /app/.cargo \
      && printf '[source.crates-io]\nreplace-with = "mirror"\n\n[source.mirror]\nregistry = "%s"\n\n[net]\ngit-fetch-with-cli = true\n' "${CARGO_MIRROR}" \
        > /app/.cargo/config.toml \
      && cp /app/.cargo/config.toml "${CARGO_HOME:-/usr/local/cargo}/config.toml"; \
    fi

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY configs ./configs

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --bin bl-mcp-gateway \
    && cp /app/target/release/bl-mcp-gateway /usr/local/bin/bl-mcp-gateway

FROM ${DEBIAN_IMAGE}

ARG APT_MIRROR=

RUN if [ -n "${APT_MIRROR}" ]; then \
      sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" \
        /etc/apt/sources.list.d/debian.sources 2>/dev/null || true; \
    fi \
    && apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /usr/local/bin/bl-mcp-gateway /usr/local/bin/bl-mcp-gateway
COPY --from=builder /app/configs/i18n /etc/bl-mcp-gateway/i18n

EXPOSE 5235
ENTRYPOINT ["/usr/local/bin/bl-mcp-gateway"]
CMD ["--mode", "allinone", "--conf", "/etc/bl-mcp-gateway/gateway.yaml", "--skip-migrate"]
