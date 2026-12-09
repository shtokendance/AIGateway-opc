# syntax=docker/dockerfile:1.7
# 基础镜像已预置：cmake/pkg-config/ca-certificates（builder）、ca-certificates/curl（runtime）
# 以及 cargo 国内源（/usr/local/cargo/config.toml），构建时不再走 apt
ARG RUST_IMAGE=registry.cidc-rp-12.joint.cmecloud.cn/blsh/rust:1.90-bookworm
ARG DEBIAN_IMAGE=registry.cidc-rp-12.joint.cmecloud.cn/blsh/debian:12-slim

FROM ${RUST_IMAGE} AS builder

# 仅在回退到官方镜像时生效的镜像加速参数
ARG APT_MIRROR=
ARG CARGO_MIRROR=

# 预置镜像已带 cmake/pkg-config；缺失时（官方镜像）才安装
RUN if ! command -v cmake >/dev/null 2>&1; then \
      if [ -n "${APT_MIRROR}" ]; then \
        sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" \
          /etc/apt/sources.list.d/debian.sources 2>/dev/null || true; \
      fi; \
      apt-get update \
      && apt-get install -y --no-install-recommends cmake pkg-config ca-certificates \
      && rm -rf /var/lib/apt/lists/*; \
    fi

WORKDIR /app
# 预置镜像已配置 crates 镜像源；显式传 CARGO_MIRROR 时以项目级配置覆盖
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
    cargo build --release --locked --bin bl-mcp-gateway \
    && cp /app/target/release/bl-mcp-gateway /usr/local/bin/bl-mcp-gateway

FROM ${DEBIAN_IMAGE}

ARG APT_MIRROR=

# 预置镜像已带 ca-certificates/curl（健康检查依赖 curl）；缺失时才安装
RUN if ! command -v curl >/dev/null 2>&1; then \
      if [ -n "${APT_MIRROR}" ]; then \
        sed -i "s|deb.debian.org|${APT_MIRROR}|g; s|security.debian.org|${APT_MIRROR}|g" \
          /etc/apt/sources.list.d/debian.sources 2>/dev/null || true; \
      fi; \
      apt-get update \
      && apt-get install -y --no-install-recommends ca-certificates curl \
      && rm -rf /var/lib/apt/lists/*; \
    fi

WORKDIR /app
COPY --from=builder /usr/local/bin/bl-mcp-gateway /usr/local/bin/bl-mcp-gateway
COPY --from=builder /app/configs/i18n /etc/bl-mcp-gateway/i18n

EXPOSE 5235
ENTRYPOINT ["/usr/local/bin/bl-mcp-gateway"]
CMD ["--mode", "allinone", "--conf", "/etc/bl-mcp-gateway/gateway.yaml", "--skip-migrate"]