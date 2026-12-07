# bl-mcp-gateway 架构说明文档

本文档基于 `bl-mcp-gateway` 当前源码整理，详细说明系统总体架构、Workspace 划分、核心模块设计、请求处理链路、配置热更新、安全模型与集群扩展机制。

---

## 1. 总体定位与设计目标

`bl-mcp-gateway` 是基于 Rust（`tokio` + `axum 0.8` + `reqwest 0.13` + `sea-orm 1.1`）构建的高性能 MCP（Model Context Protocol）网关，严格对齐 `AmoyLab/Unla` 的数据面与控制面协议行为：

- **统一协议适配**：将存量 REST/HTTP API 与上游 MCP Server（`stdio` / `sse` / `streamable-http`）统一暴露为标准 MCP 服务端点。
- **零改造成本兼容**：原生解析 Unla YAML 配置与 Go `text/template` + Sprig 模板语法，直接复用 `unla/web` 管理后台前端。
- **高并发低延迟**：采用 `tokio::sync::watch` 无锁读快照路由（`HotState`）、TCP `NODELAY`、连接池复用与异步流式 SSE 转发。
- **灵活部署形态**：单一二进制支持 `--mode allinone`（一体部署）、`--mode gateway`（纯数据面）与 `--mode apiserver`（纯控制面）。

---

## 2. 系统总体架构

```mermaid
flowchart TD
    subgraph Clients["客户端与控制台"]
        C1["MCP Client (Stateful Streamable HTTP /mcp)"]
        C2["MCP Client (Stateless 2026-07-28 /mcp)"]
        C3["MCP Client (Legacy SSE /sse + /message)"]
        WEB["Admin Web UI (unla/web SPA)"]
        OPS["CLI / DevOps (reload, test, convert-openapi)"]
    end

    subgraph Binary["bl-mcp-gateway (mcp-gateway-bin)"]
        SPA["Static SPA Fallback Middleware"]
        subgraph ControlPlane["控制面 (mcp-apiserver)"]
            API["REST API (/api/*)"]
            JWT["JWT & Multi-Tenant RBAC"]
            OAI["OpenAPI 3.x / Swagger 2.0 Importer"]
            CAP["Capabilities Cache & Background Sync"]
            CHAT["Chat Persistence Store"]
        end

        subgraph DataPlane["数据面 (mcp-core)"]
            GW["Gateway Router (/:prefix/mcp, /sse, /message)"]
            OAUTH["Built-in OAuth2 Server (/authorize, /token, /register, /revoke)"]
            SESS["SessionStore (Memory / Redis Streams)"]
            EXEC["HttpExecutor (REST->MCP + Decompress + Proxy)"]
            ACL["InternalNetworkAcl (SSRF + DNS Pinning)"]
            STDIO["StdioPool (onStart / onDemand / preinstalled)"]
            METRICS["Prometheus Metrics (/metrics)"]
        end

        subgraph StateLayer["配置与状态层 (mcp-store + mcp-config + mcp-template)"]
            HOT["HotState (watch::Receiver<Arc<StateSnapshot>>)"]
            STORE["ConfigStore (Memory / Disk / DB / API)"]
            NOTIF["ReloadNotifier (Signal SIGHUP / API / Redis / Composite)"]
            TPL["Go text/template + 111 Sprig/Unla Funcs"]
        end
    end

    subgraph Backends["下游与基础设施"]
        REST["REST / HTTP Services"]
        UP_STDIO["Local STDIO MCP Subprocesses"]
        UP_MCP["Upstream SSE / Streamable HTTP MCP"]
        DB["SQLite / PostgreSQL / MySQL (SeaORM 8 Unla Tables) / Disk YAML"]
        REDIS["Redis Single/Cluster/Sentinel (Streams / OAuth2 / Reload)"]
        OTEL["OTLP Collector / Prometheus"]
    end

    C1 & C2 & C3 --> GW
    C1 & C2 & C3 -. "OAuth2 PKCE / Bearer" .-> OAUTH
    WEB --> SPA --> API
    OPS --> NOTIF

    API --> JWT --> STORE
    API --> OAI --> STORE
    API --> CAP
    API --> CHAT
    STORE --> NOTIF --> HOT

    GW --> HOT
    GW --> OAUTH
    GW --> SESS
    GW --> EXEC
    GW --> STDIO
    GW --> METRICS

    EXEC --> TPL
    EXEC --> ACL --> REST
    EXEC --> UP_MCP
    STDIO --> TPL
    STDIO --> UP_STDIO
    STORE --> DB
    SESS -.-> REDIS
    OAUTH -.-> REDIS
    NOTIF -.-> REDIS
    METRICS -.-> OTEL
```

---

## 3. Workspace Crate 拓扑与源码职责

项目采用 Cargo Workspace（Rust 2024 Edition）组织为 6 个内聚 Crate，依赖方向严格单向无环：

```mermaid
flowchart LR
    BIN["mcp-gateway-bin"] --> CORE["mcp-core"]
    BIN --> API["mcp-apiserver"]
    BIN --> STORE["mcp-store"]
    BIN --> CFG["mcp-config"]
    BIN --> TPL["mcp-template"]

    API --> STORE
    API --> CORE
    API --> CFG

    CORE --> STORE
    CORE --> CFG
    CORE --> TPL

    STORE --> CFG
```

### 3.1 `crates/mcp-template` — Go 模板引擎

原生 Rust 实现的 Go `text/template` 兼容引擎，不依赖外部 Go 运行时：

| 文件 | 职责 |
| --- | --- |
| `src/parser.rs` | 词法与 AST 解析：支持 `{{- ... -}}` 空白裁剪、管道 `\|`、变量声明/重赋值（`$x := ...` / `$x = ...`）、根上下文 `$`、`if/else if/else`、`range`、`with`、`define/template/block`、括号链式字段访问 `(index .Items 0).Title`。 |
| `src/eval.rs` | 求值引擎：包含最大嵌套深度保护（64 层）、truthy 语义、模板定义表收集与递归渲染。 |
| `src/funcs.rs` | 内置 **111 组** 函数：Unla 专属函数（`env`、`fromJSON`、`toJSON`、`safeGet`、`safeGetOr`）及常用 Sprig 字符串/集合/字典/正则/编解码（含 `b32enc`/`b32dec`/`sha256sum`）/路径（`base`/`dir`/`ext`/`clean`/`isAbs`）/随机/数学/时间（含 `htmlDate`）/类型判断函数。 |
| `src/context.rs` | 定义 `TemplateContext`（`Args` / `Config` / `Request` / `Response`），提供 HTTP Header 规范化（`canonical_header_key`）、JSON 字符串参数归一化与响应数组预处理（`preprocess_response_data`）。 |

### 3.2 `crates/mcp-config` — 配置模型与校验器

| 文件 | 职责 |
| --- | --- |
| `src/mcp.rs` | MCP 业务配置结构体（`MCPConfig`、`RouterConfig`、`ServerConfig`、`ToolConfig`、`ArgConfig`、`PromptConfig`、`MCPServerConfig`、`CORSConfig`、`AuthConfig`），提供工具/提示词转 MCP JSON Schema 与全局校验（名称 ≤ 50 字符、路由前缀归一化与全局唯一性、server/tool 引用完整性）。 |
| `src/app.rs` | 运行时应用配置（`GatewayAppConfig`、`ApiServerAppConfig`），涵盖存储、数据库、Redis、Notifier、Session、Forward、SSRF ACL、Metrics、Logging、OTLP Tracing、JWT 与 Web 运行时配置。 |
| `src/env.rs` | YAML `${VAR}` 与 `${VAR:default}` 环境变量展开引擎。 |

### 3.3 `crates/mcp-store` — 持久化、版本化与热重载状态

| 文件 | 职责 |
| --- | --- |
| `src/store.rs` | `ConfigStore` 异步 Trait、版本结构 `MCPConfigVersion`（含 SHA-256 哈希去重、软删除全版本 `is_active: false`、删后重建续接版本号并保留 `createdAt`），以及 `MemoryStore` 与 `DiskStore`（YAML 目录 + `.versions/*.json` + mtime 增量检测）。 |
| `src/db.rs` | 基于 **SeaORM 1.1** 的 `DbStore`（支持 **SQLite / PostgreSQL / MySQL**），实体与 Unla GORM 1:1 对齐（`mcp_configs`、`mcp_config_versions`、`active_versions`），并通过自定义 `FlexId` 透明兼容既有 Go Unla MySQL `BIGINT UNSIGNED` 主键列；启动时按 `database.auto_migrate` 委派 `migration.rs` 执行版本化迁移，支持 SHA-256 哈希去重、版本裁剪（`revision_history_limit`）与软删除恢复。 |
| `src/migration.rs` | 统一跨库版本化 Schema 迁移引擎（`schema_migrations` 版本表 + SHA-256 checksum 记录）：兼容 **SQLite / PostgreSQL / Oracle MySQL 5.7/8.0/8.4+**（MySQL 使用标准 `ALTER TABLE ADD COLUMN` 并仅忽略重复列错误，规避 MariaDB 专属 `ADD COLUMN IF NOT EXISTS` 语法报错）；启动期具备零锁快路径检查，需执行 DDL 时通过独立单连接（`max_connections(1)`）加会话级分布式锁（PostgreSQL `pg_advisory_lock` / MySQL `GET_LOCK`）串行化多副本并发迁移。 |
| `src/redis_client.rs` | `UniversalRedis` 统一异步客户端，1:1 对齐 Unla 支持 `single` / `cluster` / `sentinel` 三种拓扑（分号/逗号多节点解析、Sentinel 独立鉴权、Cluster 自动忽略 `db`）及 Redis Streams（`XADD`/`XREAD`），并在启动期执行 `PING` Fail-Fast 探活。 |
| `src/api_store.rs` | 只读远程 HTTP JSON 配置拉取后端（`storage.type: api`，支持 `config_json_path` 嵌套键、数组数字下标与 `#` 投影提取）。 |
| `src/state.rs` | `StateSnapshot`（编译期路由表，严格按 `server.allowedTools` 过滤暴露工具，最长前缀匹配 `match_prefix`）与 `HotState`（基于 `tokio::sync::watch<Arc<StateSnapshot>>` 的零锁读切换）。 |
| `src/tenant_auth.rs` | `TenantAuthState` 无锁租户 JWT 密钥快照（`watch::Receiver<Arc<HashMap<String, String>>>`）与只读 DB 加载器 `DbTenantSecretLoader`，与 `HotState` 共享热重载链路。 |
| `src/notifier.rs` | 多模式重载通知器：`LocalNotifier`、`SignalNotifier`（Unix `SIGHUP`）、`ApiNotifier`（`POST /_reload`，支持独立 `notifier.api.port`）、`RedisNotifier`（基于 `UniversalRedis` + Redis Streams `XADD MAXLEN 1` / `XREAD`，载荷为完整 `MCPConfig` JSON 或 `null`，与 Unla 1:1 互通）、`CompositeNotifier`。 |

### 3.4 `crates/mcp-core` — MCP 数据面与安全执行引擎

| 文件 | 职责 |
| --- | --- |
| `src/router.rs` | 数据面总入口：健康探针、Prometheus `/metrics`（覆盖全部请求结果含 404/401/OPTIONS）、W3C `traceparent` 入站提取、前缀路由、CORS 预检与响应头、OAuth2 Bearer 及**按租户绑定的 JWT（`HS256`/`HS384`/`HS512`）调用期鉴权**（发现与列表类方法如 `initialize`/`tools/list`/`prompts/list`/`resources/list`/`server/discover` 免鉴权，`tools/call`/`prompts/get`/`resources/read` 等执行调用强校验），以及 **3 种 MCP 传输协议** 与 JSON-RPC 分发逻辑。 |
| `src/jwt.rs` | 数据面多租户 JWT 验签器（基于 `aws-lc-rs`）：支持 `HS256`/`HS384`/`HS512`（拒绝 `alg: none` 等非 HMAC 算法），校验 `exp`/`nbf`，并将完整 JSON Payload 注入 `RequestWrapper.claims`（模板 `.Request.Claims.*`）。 |
| `src/protocol.rs` | JSON-RPC 2.0 封包与 MCP 协议常量（`APP_NAME = "mcp-gateway"`、`LATEST_PROTOCOL_VERSION = "2024-11-05"`、`PROTOCOL_VERSION_20260728 = "2026-07-28"`、标准错误码 `-32700`/`-32600`/`-32601`/`-32602`/`-32001`/`-32020`/`-32022`）。 |
| `src/executor.rs` | REST->MCP 工具执行器与上游 HTTP/SSE MCP 代理：支持路径转义、Query/Header/JSON Body/Multipart Form-Data、`tools[].headers` 与 `mcpServers[].headers` 模板渲染（含 `.Request.Claims.*` 且先剥离客户端伪造的同名头）、`forward` 透传优先级控制、W3C `traceparent` 出站注入、代理（HTTP/SOCKS5）、`307`/`308` 方法与 Body 保留及跨源鉴权头剥离、多级内容解压（`gzip`/`deflate`/`br`/`zstd`）、二进制图片/音频 Base64 转换、以及上游 SSE/Streamable HTTP 自动握手。 |
| `src/stdio.rs` | `StdioPool` 子进程管理器：支持 `onStart`（预热常驻）、`onDemand`（按需即用即毁）、`preinstalled`（启动校验），自动完成 `initialize` + `notifications/initialized` 握手；当 `env` 引用 `.Request` 时自动降级为请求级隔离进程。 |
| `src/session.rs` | 会话管理与事件重放缓冲区（`Last-Event-ID`），提供可插拔 `ClusterSessionBackend`（内存单机 / `RedisClusterBackend`，基于 `UniversalRedis` + Redis Streams，元信息 `{id, created_at, prefix, type, request, extra}` 与事件 `{action, meta, message: {Event, Data: <base64>}}` 1:1 兼容 Go Unla 跨副本互通）。 |
| `src/oauth.rs` | 内置 OAuth 2.1 / RFC 6749 + RFC 7591 + RFC 7636（PKCE `S256`/`plain`）+ RFC 7009（Revocation）预授权服务器，支持 Memory 与 `UniversalRedis` 无状态直连存储（键前缀与 JSON 字段 `client`/`code`/`token` 1:1 对齐 Go Unla；在 `--conf` 未配置 `auth.oauth2` 时自动不挂载 OAuth2 路由）。 |
| `src/acl.rs` | 内网 SSRF 防护（`InternalNetworkAcl`）：拦截回环/私网/链路本地/IPv4-mapped IPv6 地址，支持域名/IP/CIDR 白名单，并通过异步 DNS 解析 + `resolve_to_addrs` 连接固定（DNS Pinning）与重定向二次校验防御 DNS Rebinding 与 302 跳转 SSRF。 |
| `src/metrics.rs` | Prometheus 指标注册表，暴露 10 组完整指标族。 |

### 3.5 `crates/mcp-apiserver` — 控制面管理服务

| 文件 | 职责 |
| --- | --- |
| `src/router.rs` | 全部 `/api/*` REST 接口、JWT 中间件、Admin 鉴权、租户隔离校验（`check_tenant_permission`）与配置热同步触发（配置了 `notifier` 且发送失败时返回 HTTP `500`，对齐 Unla）。 |
| `src/auth_store.rs` | 基于 **SeaORM 1.1** 的用户/租户/关联表管理（支持 SQLite / PostgreSQL / MySQL 与内存回退），表结构 1:1 对齐 Unla（`users`、`tenants`、`user_tenants`，使用 `FlexId` 兼容 MySQL `BIGINT UNSIGNED`），数据库模式下无状态直连查询支持多副本强一致，密码使用 `bcrypt` 哈希，强制校验租户前缀非根 `/` 且无父子前缀冲突。 |
| `src/jwt.rs` | HMAC-SHA256 JWT 签发与校验（纯 `aws-lc-rs` 实现），Claims 字段（`user_id`、`username`、`role`、`exp`、`iat`、`nbf`）及 `alg == "HS256"` / `nbf` 校验与 Go Unla 1:1 互通（兼容历史 `sub` 别名）。 |
| `src/openapi.rs` | OpenAPI 3.0 / 3.1（含 `allOf`、`$ref`、nullable 类型数组）与 Swagger 2.0 解析器，自动跳过响应字段（`id`/`createdAt`/`response*`），生成标准 `MCPConfig`。 |
| `src/capabilities.rs` | 服务端能力缓存（TTL + 后台周期刷新 + 创建时异步预热 + 上游失败时返回陈旧缓存降级）。 |
| `src/chat_store.rs` | 基于 **SeaORM 1.1** 的 Playground 聊天会话与消息持久化（1:1 对齐 Unla `sessions`、`messages` 表，并附带 `chat_settings` 持久化 System Prompt，支持多副本无状态直连与内存回退）。 |
| `src/i18n.rs` | 中英文（`zh` / `en`）国际化文案：启动时自动加载 `i18n.path` 下的 Unla TOML 文件（`en.toml` / `zh.toml`）覆盖内置字典，根据 `Accept-Language` / `X-Lang` 动态返回一致的 `message` / `error`。 |

### 3.6 `crates/mcp-gateway-bin` — 可执行入口与运维工具

| 文件 | 职责 |
| --- | --- |
| `src/main.rs` | CLI 解析（`version`、`migrate [up\|status]`、`test`、`reload`、`convert-openapi`、`render-template`、`mock-server` 与主服务运行，支持 `--skip-migrate` / `SKIP_AUTO_MIGRATE=true`）、PID 文件写入与优雅停机（`SIGINT`/`SIGTERM` + STDIO 子进程回收）。 |
| `src/lib.rs` | 应用组装器（`build_app_with_stdio`）：根据 `RunMode` 组合路由、加载 `i18n.path` TOML、执行 Redis Fail-Fast `PING`、按 `auth.oauth2` 条件挂载 OAuth2、归一化 `reload_interval`（≤1s 回退 600s）、初始化存储/通知/会话/指标/能力缓存，挂载 SPA 静态回退（兼容 `/` 与 `/web/*` 前缀）与内部 `/_reload` 端点。 |
| `src/telemetry.rs` | 日志与链路追踪：注册全局 W3C `TraceContextPropagator`；支持 Console / Zap 兼容 JSON 行日志（含 `time_zone`、`time_format` Go 布局转换与 `trace_id` 注入）、按大小/天数/份数滚动及 gzip 压缩；支持 OpenTelemetry OTLP（gRPC / HTTP）采样、`insecure` 协议补全与自定义 `headers` 导出。 |
| `src/mock_server.rs` | 内置测试用 Mock REST 后端（用户 CRUD + Multipart 头像接口）。 |

---

## 4. 核心请求处理链路

### 4.1 MCP 数据面三种传输协议对比

| 特性 | Stateful Streamable HTTP | Modern Stateless (`2026-07-28`) | Legacy SSE |
| --- | --- | --- | --- |
| **端点** | `POST/GET/DELETE /:prefix/mcp` | `POST /:prefix/mcp` | `GET /:prefix/sse` + `POST /:prefix/message?sessionId=...` |
| **触发条件** | 无 `2026-07-28` 标识 | `method == "server/discover"` 或头/体声明 `2026-07-28` | SSE 专用路径 |
| **响应格式** | `text/event-stream`（`event: message\ndata: ...\n\n`） | `application/json`（含 `resultType`/`ttlMs`/`cacheScope`） | POST 返回 `202 Accepted`，结果经 SSE 异步推送 |
| **会话管理** | `initialize` 分配 `Mcp-Session-Id`，`DELETE` 销毁（`200`） | 完全无状态（无 `Mcp-Session-Id`），拒绝 `initialize`/`ping` | 建连推送 `event: endpoint`，支持 `Last-Event-ID` 重放 |
| **规范头校验** | `Accept` 需含 `application/json` 与 `text/event-stream`；`Content-Type: application/json` | 强校验 `MCP-Protocol-Version`、`_meta["io.modelcontextprotocol/protocolVersion"]`、`Mcp-Method`、`Mcp-Name`（支持 `=?base64?...?=`） | `/message` 校验 `sessionId` -> `Content-Type` -> JSON |

### 4.2 REST 工具执行时序（`tools/call`）

```mermaid
sequenceDiagram
    participant Client as MCP Client
    participant Router as mcp-core Router
    participant Hot as HotState Snapshot
    participant Exec as HttpExecutor
    participant Tpl as mcp-template
    participant ACL as InternalNetworkAcl
    participant Up as Upstream REST API

    Client->>Router: POST /:prefix/mcp (tools/call)
    Router->>Hot: snapshot().match_prefix(path)
    Hot-->>Router: ResolvedEndpoint (RestServer + ToolConfig)
    Router->>Exec: execute_rest_tool(server, tool, args, incoming_req)
    Exec->>Exec: 1. 填充 arg 默认值 & 处理 forward.mcp_arg 头合并
    Exec->>Tpl: 2. 渲染 server.config 模板
    Exec->>Tpl: 3. 对 path 参数 URL 转义后渲染 tool.endpoint
    Exec->>ACL: 4. resolve_and_check_async (SSRF 检查 + DNS Pinning)
    Exec->>Exec: 5. 拼装 Query / 透传 Header / 渲染 tool.headers / 渲染 Body 或 Form-Data
    Exec->>Up: 6. 发送 HTTP 请求（支持代理 & 重定向 SSRF 二次校验）
    Up-->>Exec: HTTP 响应（状态码 / Content-Type / Content-Encoding / Body）
    Exec->>Exec: 7. 多级解压 (gzip/deflate/br/zstd) & 二进制识别 (image/audio -> Base64)
    Exec->>Tpl: 8. 如配置 responseBody，预处理数据并渲染输出模板
    Exec-->>Router: CallToolResult (合并 tool.meta，始终序列化 isError)
    Router-->>Client: JSON-RPC 2.0 响应 + 更新 Prometheus Metrics
```

### 4.3 配置热更新与无锁切换机制

```mermaid
flowchart LR
    A["API 变更 (POST/PUT/DELETE/activate)"] --> B["ConfigStore 写入 + 版本持久化"]
    B --> C["本机 HotState.reload()"]
    B --> D["ReloadNotifier.notify_reload()"]
    D --> E1["Signal: kill -HUP <pid>"]
    D --> E2["API: POST /_reload"]
    D --> E3["Redis Streams (Single/Cluster/Sentinel)"]
    E1 & E2 & E3 --> F["Gateway 订阅循环: store.list()"]
    F --> G["watch::Sender::send(Arc<StateSnapshot>)"]
    F --> H["StdioPool.prestart() (销毁失效进程 / 预热新 onStart 进程)"]
```

- **零读写锁争用**：请求路径仅调用 `hot_state.snapshot()` 克隆一个 `Arc<StateSnapshot>`，热重载期间正在处理的请求继续安全使用旧快照，新请求原子切换到新快照。
- **配置版本去重与软删语义**：
  - `Update` 时计算配置内容的 SHA-256 哈希，若与最新激活版本完全一致则跳过版本号递增。
  - `Delete` 时写入一条 `action_type: "Delete"` 记录，并将该配置的**全部历史版本**标记为 `is_active: false`。
  - 激活历史版本或删除后重新创建同名配置，会延续 `latestVersion + 1` 并保留原始 `createdAt`。

---

## 5. 安全模型设计

### 5.1 控制面多租户 RBAC

- **身份认证**：除 `/api/runtime-config`、`/api/auth/login`、`/api/auth/oauth/providers` 外，所有 `/api/*` 均需 `Authorization: Bearer <JWT>`。
- **角色隔离**：
  - `admin`：可管理用户、租户、跨租户配置及全局 `/api/mcp/configs/sync`。
  - `normal`：仅可访问所属租户列表内的配置与租户信息；创建/修改 MCP 配置时，所有 `routers[].prefix` 必须满足 `routerPrefix == tenantPrefix` 或以 `tenantPrefix + "/"` 开头。
- **租户前缀约束**：禁止创建前缀为 `/` 的租户（默认租户 `default` 前缀为 `/gateway`），禁止重名及父子路径重叠（如已有 `/team-a` 则拒绝 `/team-a/sub`）。

### 5.2 数据面 Header 透传优先级（1:1 对齐 Unla）

当调用 REST 工具时，请求头按以下严格顺序合并（后者覆盖前者）：

1. **客户端入站 Header** + **`forward.mcp_arg.key_for_header` 参数提取的 Header**：
   - 若 `forward.enabled == false`：默认透传非 hop-by-hop Header（向后兼容）。
   - 若 `forward.enabled == true`：若 `allow_headers` 非空则**独占生效**（仅放行白名单，忽略 `ignore_headers`）；仅当 `allow_headers` 为空时启用 `ignore_headers` 黑名单。
   - `forward.header.override_existing` 控制 `mcp_arg` 是否允许覆盖同名入站 Header。
2. **`tool.headers` 模板渲染结果**：**始终覆盖**入站与 `mcp_arg` 的同名 Header。
3. **`args` 中 `position: header` 的参数**：最终写入（空值自动跳过）。

### 5.3 SSRF 防护与 DNS Pinning

启用 `tool_access.internal_network.enabled: true`（或环境变量 `MCP_ENABLE_ACL=true`）后：
- 阻断 `localhost`、`*.local`、IPv4 私有网段（`10/8`、`172.16/12`、`192.168/16`）、回环（`127/8`、`::1`）、链路本地（`169.254/16`、`fe80::/10`）、CGNAT（`100.64/10`）及 IPv4-mapped IPv6 地址。
- 支持通过 `allowlist` 精确放行域名、IP 或 CIDR（如 `10.0.0.0/24`）。
- 发起请求前异步解析全部 DNS 记录，将校验通过的 IP 固定到 `reqwest::Client`（防止 TOCTOU DNS Rebinding），并在自定义重定向钩子中对每次 3xx 跳转目标二次校验。

### 5.4 内置 OAuth2 预授权服务器

当路由配置 `auth.mode: oauth2` 时，网关自动校验 `Authorization: Bearer <token>`（缺失或失效返回 `401` + `WWW-Authenticate: Bearer ...`），并内置完整 OAuth2 端点：
- `GET /.well-known/oauth-authorization-server`（元数据发现）
- `POST /register`（RFC 7591 动态客户端注册，强校验非空 `redirect_uris`）
- `GET/POST /authorize`（严格精确匹配 `redirect_uri`，支持 PKCE `S256`/`plain`）
- `POST /token`（支持 `authorization_code`、`refresh_token`、`client_credentials`，支持 `Basic` 与表单鉴权，授权码一次性消费防暴力枚举）
- `POST /revoke`（RFC 7009 令牌撤销，未知令牌返回 `400 invalid_grant`）

*(说明：外部第三方 Google / GitHub 社交 OAuth 登录不在本系统范围内，`GET /api/auth/oauth/providers` 固定返回 `{ "providers": {} }`。)*

---

## 6. 多副本集群与可观测性

### 6.1 多副本水平扩展架构

在多实例部署场景下，可通过共享组件实现完全无状态扩展，且数据库表与 Redis 协议均可与存量 Go Unla 集群无缝平滑切换：
- **配置与认证/聊天数据库（SeaORM 1.1，1:1 Unla 8 张表）**：
  - 配置域：`mcp_configs`、`mcp_config_versions`、`active_versions`
  - 认证与多租户域：`users`、`tenants`、`user_tenants`（无状态直连查询，任一副本修改用户启停/权限即时全局生效）
  - 聊天域：`sessions`、`messages`（版本化迁移自动补齐 `prompts`、`reasoning_content`、`tenants.jwt_secret_key` 列）+ `chat_settings` + `schema_migrations`（支持 K8s `initContainer` 提前执行 `bl-mcp-gateway migrate up`，主容器 `--skip-migrate` 使用最小权限账号运行）
- **重载广播（Redis Streams）**：`notifier.type: redis` 支持 `cluster_type: single | cluster | sentinel`，通过 `XADD <topic> MAXLEN 1` / `XREAD BLOCK` 广播至全部 Gateway 副本。
- **跨副本 SSE 会话路由（Redis Streams）**：`session.type: redis` 支持 `single | cluster | sentinel`，使用 `{prefix}:{id}` 与 `{prefix}:ids` 存储会话元数据，通过 Redis Streams 将跨节点响应事件与 `DELETE /mcp` 销毁信号精准投递至持连节点。
- **共享 OAuth2 令牌**：`auth.oauth2.storage.type: redis` 支持 `single | cluster | sentinel`，无状态直连 Redis（`oauth:client:`、`oauth:code:`、`oauth:token:`），任意副本调用 `/revoke` 全集群即时生效。

### 6.2 可观测性（Metrics / Tracing / Logging）

- **Prometheus 指标**（默认 `GET /metrics`，前缀 `mcp_gateway`）：
  - HTTP：`http_requests_total`、`http_request_duration_seconds`、`http_requests_inflight`
  - MCP：`mcp_requests_total`、`mcp_request_duration_seconds`、`mcp_requests_inflight`
  - Tool：`tool_execution_total`、`tool_execution_duration_seconds`、`tool_execution_inflight_requests`
  - Session：`active_sessions`
- **OpenTelemetry 链路追踪**：支持 `grpc` / `http` OTLP 导出、比例采样，及 `tracing.capture` 下游请求/响应/错误字段模板采集（含 UTF-8 安全截断）。
- **结构化日志**：支持 `console` 与 Zap 风格 JSON 行日志，支持文件轮转（`max_size` / `max_age` / `max_backups` / `compress`）。
