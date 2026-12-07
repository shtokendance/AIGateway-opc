FROM rust:1.85-bookworm AS builder
WORKDIR /app
COPY . .
RUN cargo build --release --bin bl-mcp-gateway

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=builder /app/target/release/bl-mcp-gateway /usr/local/bin/bl-mcp-gateway
COPY configs /etc/bl-mcp-gateway
EXPOSE 5235
ENTRYPOINT ["/usr/local/bin/bl-mcp-gateway"]
CMD ["--mode", "allinone", "--conf", "/etc/bl-mcp-gateway/mcp-gateway.yaml"]
