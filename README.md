# bl-mcp-gateway

基于 Rust（`axum` + `tokio` + `reqwest` + `sqlx`）构建的高性能 MCP Gateway，严格对齐 `AmoyLab/Unla` 的数据面与控制面能力，整包复用 `unla/web` 管理后台并原生兼容存量 Go `text/template` YAML 配置。

## 文档导航

* 架构说明：[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
* 详细使用手册：[docs/USAGE.md](docs/USAGE.md)
* 早期设计方案：[docs/SOLUTION.md](docs/SOLUTION.md)
* 实施计划：[docs/PLAN.md](docs/PLAN.md)

## 快速启动与测试

```bash
# 运行全部工作区测试
cargo test --workspace

# 编译并启动 All-In-One 模式
cargo build --release --bin bl-mcp-gateway
./target/release/bl-mcp-gateway --mode allinone --host 0.0.0.0 --port 5235 --config-dir ./data/configs
```
