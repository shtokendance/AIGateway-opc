# bl-mcp-gateway 技术架构与整体解决方案

本项目（`bl-mcp-gateway`）是对 Go 版 `AmoyLab/Unla`（v0.10.0）的 **100% 功能复刻与 Rust 化重构**：
* **前端零重写**：整包复用 `unla/web`（React 18 + Vite + HeroUI + Monaco + `@modelcontextprotocol/sdk`），Rust 后端严格对齐其 `/api/*` 与 `/mcp` 契约；
* **存量 YAML 零修改迁移**：自研 Go `text/template` + `sprig` 子集解释器（`mcp-template`），直接解析并求值 `unla` 存量 YAML；
* **高性能网络与并发底座**：复用 `h5i-ai-gateway` 的 `axum` + 入站 `TCP_NODELAY`、全进程共享 `reqwest`（`rustls` + HTTP/2 连接池）、有界 LRU + Redis 双层缓存与 PostgreSQL `SERIALIZABLE` Group Commit 模式。

---

## 1. 总体架构

```mermaid
flowchart TD
    Web["unla/web 静态前端 (整包复用)"] -->|"REST /api/* (JWT + YAML)"| API["mcp-apiserver (Axum 控制面)"]
    Web -->|"Streamable HTTP (/mcp)"| GW["mcp-gateway (Axum + TCP_NODELAY 数据面)"]
    Clients["外部 MCP Clients (Claude / Cursor / SDK)"] -->|"SSE (/sse, /message) & Streamable HTTP (/mcp)"| GW

    GW -->|"路由 & 策略"| Core["mcp-core (Session / Auth / ACL / Tool / ResponseChain)"]
    Core -->|"Go text/template + sprig 求值"| Tmpl["mcp-template"]
    Core -->|"REST-to-MCP & HTTP/SSE 上游"| Pool["共享 reqwest 连接池 (rustls + HTTP/2)"]
    Core -->|"STDIO 上游"| Proc["tokio::process 子进程托管池"]
    Core -->|"OAuth2 预认证"| Auth["内置 OAuth2 Server (Metadata/Authorize/Token/Revoke)"]

    API -->|"配置 CRUD / 版本历史 / 回滚 / 租户用户"| Store["mcp-store (SQLite / PostgreSQL / MySQL / Disk)"]
    API -->|"配置变更通知 (Signal / HTTP / Redis PubSub)"| GW
    Core -->|"热更新状态 / 分布式 Session"| Store
```

---

## 2. Workspace Crate 分层

```text
bl-mcp-gateway/
├── Cargo.toml
├── docs/
│   ├── SOLUTION.md          # 本架构方案
│   └── PLAN.md              # Phase 1 ~ Phase 4 详细 TDD 实施计划
└── crates/
    ├── mcp-config/          # [Phase 1] unla YAML/JSON 全量模型、环境变量展开、Schema 校验、Tool/Prompt Schema 生成
    ├── mcp-template/        # [Phase 1] Go text/template + sprig 子集解释器 (dot 路径、管道、if/range、fromJSON/toJSON/safeGet/env)
    ├── mcp-store/           # [Phase 2] 配置持久化 (Disk/SQLite/PG/MySQL)、版本控制与热更新 Notifier (Signal/HTTP/Redis)
    ├── mcp-core/            # [Phase 2-3] MCP 协议栈 (SSE + StreamableHTTP)、Session、REST-to-MCP、MCP Proxy (SSE/HTTP/STDIO)、OAuth2、ACL
    ├── mcp-apiserver/       # [Phase 3] 100% 兼容 unla/web 的控制面 (/api/auth, /api/mcp/configs, /api/openapi/import, /api/chat)
    └── mcp-gateway-bin/     # [Phase 4] 统一启动二进制 (allinone / 独立 gateway / 独立 apiserver)、静态前端托管、Prometheus & OTel
```

---

## 3. 核心设计细节

### 3.1 Go `text/template` 兼容引擎（`mcp-template`）
* **上下文模型**：完全对齐 `unla/internal/template/context.go`：
  * `.Args`（工具入参，预处理数组/嵌套对象）
  * `.Config`（Server 级配置，支持二次渲染）
  * `.Request`（`Headers`、`Query`、`Cookies`、`Path`、`Body`）
  * `.Response`（`Data`、`Body`）
  * `env "KEY"` 函数
* **语法与函数子集**：
  * `{{ .Path.To.Field }}`、管道 `a | b | c`、括号分组 `( ... )`、字符串/数字/布尔字面量、变量赋值 `$x := ...`；
  * 控制流：`{{ if ... }}...{{ else if ... }}...{{ else }}...{{ end }}`、`{{ range ... }}...{{ end }}`、`{{ with ... }}...{{ end }}`、空白裁剪 `{{- ... -}}`；
  * 内置与 `sprig` 常用函数：`env`、`fromJSON`、`toJSON`、`safeGet`、`safeGetOr`、`default`、`empty`、`coalesce`、`trim`、`upper`、`lower`、`replace`、`contains`、`hasPrefix`、`hasSuffix`、`split`、`join`、`b64enc`、`b64dec`、`urlquery`、`now`、`date`、`uuidv4`、`add`/`sub`/`mul`/`div`、`eq`/`ne`/`lt`/`le`/`gt`/`ge`/`and`/`or`/`not`/`len`。

### 3.2 `h5i-ai-gateway` 网络层与并发特性融合
1. **入站 `TCP_NODELAY`**：`axum::serve::ListenerExt::tap_io` 关闭 Nagle 算法，消除 SSE 事件与 JSON-RPC 小包 ~40ms 延迟 ACK。
2. **共享出站客户端**：全进程共享 `reqwest::Client`（`rustls` + HTTP/1.1 & HTTP/2 + 连接池），支撑 REST-to-MCP 工具调用及上游 SSE/StreamableHTTP MCP 代理。
3. **SSRF 防护（`internalNetworkACL`）**：请求发出前在解析/连接边界校验目标 IP/CIDR，阻止未授权访问内网与云元数据地址。
4. **可观测性**：`tracing` 结构化日志 + Prometheus `/metrics` + OpenTelemetry Trace（含 `downstream_error` / `downstream_request` 脱敏采样）。

### 3.3 `unla/web` 前端接口契约兼容
`mcp-apiserver` 严格对齐 `web/src/services/api.ts` 与 `systemprompt.ts` 的全部路径、HTTP Method、Content-Type 与返回结构（`{ data: ... }`）：
* `/api/runtime-config`
* `/api/auth/login`、`/api/auth/user`、`/api/auth/user/info`、`/api/auth/users*`、`/api/auth/tenants*`
* `/api/mcp/configs`（`GET`/`POST application/yaml`/`PUT application/yaml`/`DELETE /:tenant/:name`）、`/api/mcp/configs/sync`、`/api/mcp/configs/names`、`/api/mcp/configs/versions`、`/api/mcp/configs/:tenant/:name/versions/:version/active`
* `/api/mcp/capabilities/:tenant/:serverName`
* `/api/openapi/import`（OpenAPI 3.0/Swagger -> `MCPConfig` YAML 转换）
* `/api/chat/sessions*`、`/api/chat/messages`、`/api/chat/systemprompt`（支持内置调试或转发上游 LLM 网关）
