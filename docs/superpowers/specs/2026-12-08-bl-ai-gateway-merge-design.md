# bl-ai-gateway 统一架构与代码合并设计方案

- **日期**：2026-12-08
- **分支**：`bl-ai-gateway`
- **合并源项目**：
  - MCP 网关：`bl-mcp-gateway`（Rust 2024 Edition，Axum 0.8，SeaORM，Unla React 前端）
  - LLM 网关：`h5i-ai-gateway`（Rust 2024 Edition，Axum 0.8，Lean 4 形式化验证内核，`h5i-app-pg`，内嵌零构建 `/ui` 管理端）
- **核心目标**：
  1. **代码彻底一体化**：单一 Rust Monorepo、单一后端二进制、对称 Crate 命名、统一配置与依赖、统一数据库迁移与可观测性，告别拼装感。
  2. **2 × 2 正交可合可拆部署**：同一套代码/镜像既可单进程 `all` 合体运行，也可按业务域（`mcp` / `llm`）、按控制面/数据面（`mcpapi,llmapi` + `mcpgateway,llmgateway`）或按 4 个原子节点独立部署与扩缩容。
  3. **前端体验一体且 `h5i-ai-gateway` 管理界面完美运行**：一次登录管理全部能力，同时保证 `h5i` 原版 `/ui` 管理界面（Dashboard / Keys / Teams / Spend / Playground 流式对话 / 离线零构建 / 严格安全头）零降级完美运行。
  4. **资产零损失**：完整保留 `bl-mcp-gateway` 的全部测试与性能优化，完整保留 `h5i-ai-gateway` 的 27 条 Lean 4 形式化证明、变异测试、`tests/ui.rs` 及 `.h5i-tests/` CVE 安全回归测试。

---

## 1. 现状调研与天然契合点

通过对两个仓库全量源码与 `Cargo.lock` 逐项审计，两套系统底层技术栈高度同源、边界天然正交：

| 维度 | `bl-mcp-gateway` | `h5i-ai-gateway` | 合并结论 |
| --- | --- | --- | --- |
| **Rust 工具链** | Edition `2024`，`resolver = "3"`，`Apache-2.0` | Edition `2024`，`resolver = "3"`，`Apache-2.0` | 完全一致 |
| **Web / 异步栈** | `axum 0.8.9`、`tokio 1.53.2`、`hyper 1.12.0`、`tower 0.5.3` | `axum 0.8.9`、`tokio 1.54.1`、`hyper 1.12.0`、`tower 0.5.3` | 完全兼容，统一至 `tokio 1.54` |
| **HTTP / TLS 栈** | `reqwest 0.13.4`、`rustls 0.23.45`、`aws-lc-rs 1.18.1` | `reqwest 0.13.5`、`rustls 0.23.46`、`aws-lc-rs 1.18.2` | 合并 `reqwest` features，零冲突 |
| **仅有的版本差异** | `redis 0.27.6`、`sha2 0.10.9` | `redis 1.8.0`、`sha2 0.11.1` | 合并时统一升级至单份 `redis 1.x` 与 `sha2 0.11` |
| **数据库层** | SeaORM（PG / MySQL / SQLite），10 张表位于 PG `public` schema | `h5i-app-pg` + `tokio-postgres`（PG 或内存），表与 outbox 自动建在独立 **`h5i_gateway` schema** | **共用同一 PostgreSQL 实例零表冲突** |
| **Redis 用途** | 会话存储、多副本重载广播、OAuth 存储（如 `DB 6`） | 可选 LLM 响应缓存（支持 `namespace` 或独立 DB） | **共用同实例，按 DB / key 前缀隔离** |
| **路由空间** | 控制面 `/api/*`；系统 `/healthz` `/ready` `/metrics` `/_reload`；OAuth `/.well-known/*` `/oauth/*`；数据面动态 `/{*path}`（建议 `/gateway/*`） | 推理 `/v1/*` `/chat/completions` `/embeddings` `/models` `/responses*` `/images/*` `/audio/*` `/anthropic/*` `/openai/*`；管理 `/key/*` `/team/*` `/model/info` `/v1/model/info` `/spend/logs` `/global/spend`；前端 `/ui` `/ui/*`；健康 `/health/liveliness` `/health/readiness` | **静态路由零冲突**（仅需对 MCP 自定义 `prefix` 增加 LLM 保留前缀校验） |
| **前端架构** | `web/`（React 18 + Vite + HeroUI SPA） | 内嵌零构建原生 HTML + CSS + ES Modules（`include_bytes!` 编译进二进制，挂载 `/ui`） | 无构建链冲突，重点做好统一入口、统一认证与代理/fallback 边界 |

---

## 2. 一体化仓库与对称 Crate 架构

合并后以统一产品名 `bl-ai-gateway` 组织代码，仅产出 **1 个统一后端二进制**（内部按 `--mode` 装配不同模块），目录和 Crate 命名在 MCP 域与 LLM 域保持完全对称：

```text
bl-ai-gateway/
├── Cargo.toml                        # 单一 Workspace，统一 [workspace.dependencies]
├── h5i-app.toml                      # 指向 crates/llm-kernel，保持 Lean 证明与变异测试可用
├── proofs/                           # 27 条 Lean 4 形式化证明（同步更新 generated/Schema.lean 相对路径）
├── .h5i-tests/                       # LiteLLM CVE 与权限隔离 HTTP 安全攻击回归测试
├── crates/
│   ├── gateway-common/               # 可选：统一顶层配置 Schema、日志/OTel、公共健康检查与 DB/Redis 辅助
│   ├── mcp-config/                   # MCP 配置模型、校验（含 LLM 保留前缀黑名单）
│   ├── mcp-template/                 # MCP Go 模板引擎与响应预处理
│   ├── mcp-store/                    # MCP 持久化（PG/MySQL/SQLite/Disk/API）、版本化迁移、共享多路复用 Redis
│   ├── mcp-core/                     # -> mcpgateway（MCP 数据面：SSE / Streamable HTTP / Stdio / OAuth / Metrics）
│   ├── mcp-api/                      # -> mcpapi（MCP 控制面：原 mcp-apiserver，/api/*）
│   ├── llm-kernel/                   # -> 原 h5i kernel（纯 Rust 决策内核：Key/Team/预算/限流/路由/结算）
│   ├── llm-providers/                # -> 原 gateway-providers（OpenAI/Anthropic/Gemini/Azure/Bedrock/Vertex 适配与定价）
│   ├── llm-server/                   # -> 原 gateway-server，拆出清晰双路由：
│   │   ├── src/                      #    - gateway_router() -> llmgateway（推理、护栏、缓存、流式、媒体）
│   │   │                             #    - api_router()     -> llmapi（/key/* /team/* /model/info /spend/* + /ui）
│   │   └── ui/                       #    - h5i 原生零构建管理界面（include_bytes! 嵌入）
│   ├── llm-bench/                    # -> 原 gateway-bench（LLM 压测工具，不打入发布镜像）
│   └── gateway-bin/                  # 唯一主入口二进制 `bl-ai-gateway`（CLI、4 模块装配、统一 migrate）
├── web/                              # 统一管理前端（React 18 + Vite + HeroUI）
├── configs/
│   ├── gateway.yaml                  # 统一配置文件示例（server / database / redis / mcp / llm）
│   ├── db/                           # 统一 DBA SQL 迁移脚本（postgres / mysql）
│   └── i18n/                         # 后端多语言字典
├── scripts/                          # 测试与运维脚本（含 test_mcp_proxy.py 等）
└── deploy/
    ├── docker/                       # 统一 Dockerfile、Dockerfile.web、nginx.conf、合体/拆分 Compose
    └── k8s/                          # K8s Deployment / InitContainer 清单
```

### 形式化验证保留说明
- `crates/llm-kernel/src/lib.rs` 中 `schema!` 宏的 `lean` 相对路径同步更新为 `"../../proofs/generated/Schema.lean"`，`h5i-app.toml` 中 `crate = "crates/llm-kernel"`。
- `crates/llm-kernel` **严禁引入任何 I/O 或外部业务逻辑依赖**，继续只依赖 `h5i-app-schema` 与 `h5i-app-sql`，确保 `h5i app prove`、`h5i app mutate`、`h5i app lint` 全量通过。

---

## 3. 2 × 2 正交运行模式（`--mode`）

系统由 **4 个原子能力模块**组成，底层使用 4 个正交布尔开关建模：

```rust
pub struct EnabledModules {
    pub mcp_gateway: bool, // MCP 数据面
    pub mcp_api: bool,     // MCP 控制面
    pub llm_gateway: bool, // LLM 数据面
    pub llm_api: bool,     // LLM 控制面 + /ui
}
```

```mermaid
flowchart TD
    ALL["all (4 合 1 全量)"]
    MCP["mcp (MCP 2 合 1)"]
    LLM["llm (LLM 2 合 1)"]
    MCPGW["mcpgateway (MCP 数据面)"]
    MCPAPI["mcpapi (MCP 控制面)"]
    LLMGW["llmgateway (LLM 数据面)"]
    LLMAPI["llmapi (LLM 控制面 + /ui)"]

    ALL --> MCP
    ALL --> LLM
    MCP --> MCPGW
    MCP --> MCPAPI
    LLM --> LLMGW
    LLM --> LLMAPI
```

### 3.1 模式与路由/端口矩阵

| `--mode` | 开启的原子模块 | 暴露路由与职责 | 默认端口 | 依赖边界 |
| --- | --- | --- | ---: | --- |
| **`all`** | `mcpgateway` + `mcpapi` + `llmgateway` + `llmapi` | 单进程全量统一 AI 网关（默认合体模式） | `5235` | 读取统一 `gateway.yaml`（`database` + `redis` + `mcp` + `llm`） |
| **`mcp`** | `mcpgateway` + `mcpapi` | 完整 MCP 网关（控制面 + 数据面） | `5235` | **不启动 LLM 引擎**，不要求 `LITELLM_MASTER_KEY` 与 `llm` 段 |
| **`mcpgateway`** | 仅 MCP 数据面 | `/{*path}`（如 `/gateway/*`）、会话、OAuth、`/metrics`、`/_reload`、`/healthz` `/ready` | `5235` | 不暴露 `/api/*` 管理接口，不启动 LLM |
| **`mcpapi`** | 仅 MCP 控制面 | `/api/*`（配置、版本、租户、用户、OpenAPI 导入、能力缓存）、`/healthz` `/ready` | `5234` | 不挂载 MCP 数据面转发，不启动 LLM |
| **`llm`** | `llmgateway` + `llmapi` | 完整 LLM 网关（推理面 + 管理面 + `/ui`） | `4000` | **不启动 MCP 引擎**，兼容统一配置 `llm:` 段或原生 LiteLLM `config.yaml` |
| **`llmgateway`** | 仅 LLM 数据面 | `/v1/chat/completions`、`/chat/completions`、`/v1/embeddings`、`/embeddings`、`/v1/messages`、`/anthropic/*`、`/v1/responses*`、`/responses*`、`/v1/images/*`、`/images/*`、`/v1/audio/*`、`/audio/*`、`/openai/deployments/{model}/*`、`/v1/models`、`/models`、`/health/*`、`/healthz` | `4000` | **零管理面与 `/ui` 暴露**；负责 Provider 转发、响应缓存、护栏、`sweeper`、`spend dispatcher` |
| **`llmapi`** | 仅 LLM 控制面 + `/ui` | `/key/*`、`/team/*`、`/model/info`、`/v1/model/info`、`/v1/models`、`/models`、`/spend/logs`、`/global/spend`、`/ui`、`/ui/*`、`/health/*`、`/healthz` | `4001` | 不初始化响应缓存、护栏、`sweeper` 与 `dispatcher`；支持忽略上游 Provider `api_key` 缺失以隔离厂商密钥 |

### 3.2 自由组合与生产典型拓扑
- 支持逗号组合自由装配（例如 `--mode mcpgateway,llmgateway` 与 `--mode mcpapi,llmapi`），由此一套镜像原生覆盖 **4 种部署拓扑**：
  1. **单容器合体**：1 组 `--mode all`（开发、测试、中小规模生产）。
  2. **按业务域双拆**：`--mode mcp` + `--mode llm`（MCP 与 LLM 独立扩缩容）。
  3. **按数据面 / 控制面双拆（高安全推荐）**：
     - 对外数据面：`--mode mcpgateway,llmgateway`（高并发无状态，0 管理接口暴露）。
     - 对内管控面：`--mode mcpapi,llmapi`（内网挂载两套控制面 API 与前端控制台）。
  4. **四节点全原子拆**：`mcpgateway` / `mcpapi` / `llmgateway` / `llmapi` 各自独立 Pod 与网络策略。

### 3.3 `llmgateway` 与 `llmapi` 拆分协同机制
1. **实时强一致**：`h5i-app-pg` 所有 Key、Team、预算、限流、预留与账单均直接走 PostgreSQL `h5i_gateway` schema 的 `SERIALIZABLE` 事务，进程内存无业务状态缓存。因此 `llmapi` 修改 Key/Team/预算后，`llmgateway` 下一个请求立即生效；`llmgateway` 扣费写入 `h5i_outbox` 后，`llmapi` 立即可查。
2. **拆分硬约束**：跨进程拆跑 `llmgateway` + `llmapi` 时，**必须共享同一 PostgreSQL（`h5i_gateway` schema）、相同的 `master_key` / `key_signing_secret` 以及一致的 `model_list` 配置**；若在拆分模式下未配置 PostgreSQL（落回内存模式），启动阶段输出明确 `WARN` 提示状态无法跨进程共享。
3. **控制面密钥隔离**：`llmapi` 单独启动时仅需加载模型名称、定价与公开元信息（用于 `/model/info` 与 `/spend/logs` 反查模型名），不调用外部 LLM Provider；应允许 `llmapi` 在未注入 `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` 等上游密钥时正常启动，缩小密钥暴露面。
4. **`/v1/models` 与 Playground 协作**：
   - `/v1/models` 与 `/models` 在 `llmgateway`（SDK 拉取模型）与 `llmapi`（`/ui` 下拉选择模型）均挂载。
   - 拆分模式下，前端 Nginx / Ingress 将 `/ui*`、`/key/*`、`/team/*`、`/model/*`、`/spend/*`、`/global/*` 路由至 `llmapi`，将 `/v1/chat/completions` 等推理路径路由至 `llmgateway`。用户在 `/ui/playground` 对话时请求自然到达 `llmgateway` 完成流式推理与计费，前端零感知。

---

## 4. 统一配置、数据库迁移与中间件策略

### 4.1 单一统一配置文件 `gateway.yaml`

告别 `--conf` + `--llm-conf` 双配置割裂，统一为一份分层清晰的 `gateway.yaml`（支持 `${ENV}` 与 `os.environ/ENV` 两种变量占位风格；单独运行 `--mode llm` 时也向下兼容直接加载原生 LiteLLM `config.yaml`）：

```yaml
server:
  host: 0.0.0.0
  port: 5235                      # 若为 0 则按 --mode 自动取默认端口
  pid: /var/run/bl-ai-gateway.pid

logger:
  level: info
  format: json
  # 默认附加 h5i_app_pg=warn，保留热路径 per-request 日志为 debug

tracing:
  enabled: false

database:                         # 统一数据库配置（MCP 与 LLM 共用）
  type: postgres                  # postgres | mysql | sqlite（LLM 持久化需 postgres）
  host: ${POSTGRES_HOST:db}
  port: ${POSTGRES_PORT:5432}
  user: ${POSTGRES_USER:root}
  password: ${POSTGRES_PASSWORD:}
  dbname: ${POSTGRES_DB:gateway-opc}
  sslmode: ${POSTGRES_SSLMODE:disable}
  auto_migrate: false             # 生产推荐由 migrate up initContainer 执行

redis:                            # 统一 Redis 连接基座
  addr: ${REDIS_ADDR:redis:6379}
  password: ${REDIS_PASSWORD:}

mcp:                              # 仅 mcpgateway / mcpapi 读取
  storage:
    type: db                      # 默认继承顶层 database
    revision_history_limit: 50
  session:
    type: redis                   # 默认继承顶层 redis，使用 db: 6
    redis:
      db: 6
      ttl: 24h
  notifier:
    type: redis
    redis:
      db: 6
  auth:
    jwt_secret_key: ${APISERVER_JWT_SECRET_KEY}
  tool_access:
    internal_network:
      enabled: false
      allowlist: ["127.0.0.1/32", "localhost"]

llm:                              # 仅 llmgateway / llmapi 读取（原生对齐 LiteLLM）
  trust_admin_jwt: true           # 允许平台 admin JWT 免二次登录访问 llmapi
  general_settings:
    master_key: os.environ/LITELLM_MASTER_KEY
    # database_url 留空时自动复用顶层 database（PostgreSQL），并切入 h5i_gateway schema
    default_max_tokens: 4096
  router_settings:
    num_retries: 2
    allowed_fails: 3
    cooldown_time: 30
    timeout: 600
    fallbacks: []
  litellm_settings:
    cache: false
    cache_params:
      type: redis                 # 可继承顶层 redis，使用独立 namespace: llm_cache 或 db: 7
      ttl: 600
      namespace: llm_cache
  model_list: []
  guardrails: []
```

### 4.2 数据库隔离与统一迁移（`migrate up` / `migrate status`）

- **PostgreSQL 双 Schema 隔离（零表冲突）**：
  - `public` schema：MCP 域 10 张表（`mcp_configs`、`mcp_config_versions`、`active_versions`、`users`、`tenants`、`user_tenants`、`sessions`、`messages`、`chat_settings`、`_bl_mcp_migrations`）。
  - `h5i_gateway` schema：LLM 域全部内核表（`settings`、`teams`、`keys`、`models`、`deployments`、`key_models`、`team_models`、`usage`、`reservations`、`h5i_outbox` 等）。
- **统一迁移命令**：
  - `bl-ai-gateway migrate up --conf gateway.yaml`：
    1. 获取分布式建议锁，执行 MCP 版本化迁移（PG/MySQL/SQLite）。
    2. 当数据库为 PostgreSQL 且未指定 `--mcp-only` 时，在同一迁移流程中调用 `h5i_app_pg::Engine::install_schema()` 幂等初始化 `h5i_gateway` schema。
  - 业务容器启动继续保持 `--skip-migrate`，由 `migrate` 容器 / K8s `initContainers` 统一先跑完再拉起后端。
- **补充加固**：为 `h5i` 的 `SpendReader`（当前为单条 `tokio_postgres::NoTls`）后续补齐 `rustls` TLS 支持与断线重连能力，适配生产强制 SSL 的 PostgreSQL。

### 4.3 Redis 统一与依赖收口
- 将 `mcp-store` 从 `redis 0.27.6` 升级到与 `llm-server` 一致的 `redis 1.x`（保留已实现的共享 `MultiplexedConnection` + 独立阻塞 `RedisStreamReader` + `tokio::join!` Pipeline 性能优化），并将 `sha2` 统一到 `0.11`，实现整个 Workspace 零重复基础库编译。
- 数据隔离：MCP 使用 `DB 6`（含会话/通知/OAuth），LLM 响应缓存使用独立 `namespace: llm_cache` 或 `DB 7`。

---

## 5. 前端一体化与 `h5i-ai-gateway` `/ui` 完美运行方案

### 5.1 统一认证：一次登录管全部（不破 Lean 证明内核）

1. **外部调用方与原生鉴权 100% 兼容**：
   - OpenAI / Anthropic / Gemini SDK 及 LiteLLM 工具继续使用 `Authorization: Bearer sk-...`（虚拟 Key）、`x-api-key`、`api-key`、`x-goog-api-key` 或 `LITELLM_MASTER_KEY`。
   - MCP 客户端继续使用租户 HS256 JWT（调用期强制校验）或 OAuth2。
   - `crates/llm-kernel` 零改动，全部 27 条形式化定理与 `.h5i-tests/` CVE 测试保持原封不动。
2. **管理台管理员 JWT 桥接（仅在 HTTP 壳层 `auth.rs`）**：
   - 管理员在统一前端通过账号密码登录获取 HS256 JWT（由 `mcp-api` 的 `JwtService` 签发，含 `role` 字段）。
   - 当 `llm.trust_admin_jwt = true` 时，`llmapi` 鉴权层在识别非 `sk-` / 非 `master_key` 的 Bearer Token 时，使用同一密钥验签该 JWT；**仅当签名有效、未过期且 `claims.role == "admin"`（且用户处于激活状态）时**，映射为内部 `Principal { org, key: 0, master: true }`。
   - 普通非管理员 JWT 严禁提权（直接返回 `401` / `403`）。
   - 效果：管理员登录一次即可无缝操作 MCP 与 LLM 全部管理功能，彻底告别在两个界面分别输账号密码和 `LITELLM_MASTER_KEY`。

### 5.2 前端界面整合路线（待最终确认选型）

两种路线均**同时保证后端原生 `/ui` 100% 完美运行**：

| 对比维度 | 路线一（推荐，彻底一体）：React 统一构建 LLM 管理页 + 保留原版 `/ui` | 路线二（快速落地）：保留 `h5i` 原版 `/ui` + `?embed=1` 去双侧栏无缝嵌入 |
| --- | --- | --- |
| **统一主入口 `/`** | 在 `web/`（React + HeroUI）中统一呈现 3 大导航组：**LLM 模型网关**（Dashboard / Keys / Teams / Spend / Playground）、**MCP 工具网关**（MCP 服务 / 配置版本）、**系统管理**（用户 / 租户） | React 侧边栏直接挂载 LLM 菜单项，右侧内容区同源嵌入 `/ui/*?embed=1`（隐藏 h5i 自带侧边栏、同步亮暗主题、复用管理员 JWT 免登录） |
| **视觉一致性** | **100% 一体**：同一套 HeroUI 组件、暗黑主题、中英文 i18n、交互与表格体验 | 中等：外框与导航统一，右侧内容区保留 h5i 原生极简 CSS 样式 |
| **原版 `/ui` 能力** | 后端完整保留 `/ui`（零构建离线兜底 + 单独 `--mode llm` 开箱即用 + `tests/ui.rs` 全绿） | 直接打开 `/ui`（非 embed）即原版完整后台；`tests/ui.rs` 全绿 |
| **实现成本** | 中等（6 个 LLM 页面，对应 ~10 个清晰 REST/SSE 接口） | 低（仅在 `ui.rs` 放宽同源 `SAMEORIGIN`/`frame-ancestors 'self'` + 少量 `main.js`/`api.js` 适配） |

---

## 6. 合并落地必须守住的 6 条硬性避坑清单

以下 6 项均来自对两套源码的逐行审计，实施时必须逐条覆盖并用自动化测试锁定：

1. **Nginx 反向代理覆盖全部 `h5i` 根路径 + 流式禁缓冲**
   - `h5i` 前端 `ui/js/api.js` 与 `ui/js/views/*.js` 调用的全部是根路径接口。
   - `deploy/docker/nginx.conf` 除 `/api/`、`/ws/` 外，必须将 `/ui`、`/ui/`、`/key/`、`/team/`、`/model/`、`/spend/`、`/global/`、`/v1/`、`/chat/completions`、`/embeddings`、`/models`、`/responses`、`/images/`、`/audio/`、`/anthropic/`、`/openai/`、`/health/` 代理到对应后端上游（合体指向 `bl-ai-gateway:5235`；拆分时管理路径指向 `llmapi:4001`，推理路径指向 `llmgateway:4000`）。
   - 对流式推理接口（`/v1/chat/completions`、`/chat/completions`、`/v1/messages`、`/anthropic/v1/messages`、`/v1/responses`、`/responses`）强制设置 `proxy_buffering off; proxy_cache off; proxy_read_timeout 600s;`，保障 Playground SSE 实时吐字与 TTFT 统计精确。
2. **单二进制 `--web-dir` 的 `serve_spa_fallback` 排除 LLM 路径**
   - 现有 `serve_spa_fallback` 仅跳过 `/api/`，会导致 `/ui/assets/v/nope.js` 或 `/v1/responses/{missing}` 的 `404` 被错误改写成 React `index.html`（`200 OK`），破坏 `tests/ui.rs` 与 API 契约。
   - 必须排除 `/ui`（含 `/ui/`）、`/v1/`、`/key/`、`/team/`、`/model/`、`/spend/`、`/global/`、`/health/`、`/responses`、`/models`、`/anthropic/`、`/openai/`。
3. **MCP 动态 `prefix` 保留字防冲突校验**
   - `mcp-core` 挂载了根通配符 `/{*path}`；虽然 Axum 0.8 (`matchit`) 会优先匹配静态和前缀路由，但若管理员误创建 `prefix` 为 `/ui`、`/v1`、`/key`、`/team`、`/model`、`/spend`、`/global`、`/openai`、`/anthropic`、`/chat`、`/embeddings`、`/models`、`/responses`、`/images`、`/audio`、`/health` 的 MCP Server，会被 LLM 路由遮蔽。
   - 需在 `mcp-config` 校验层明确拦截上述保留前缀（推荐 MCP 路由统一放在 `/gateway/*` 或 `/mcp/*` 下）。
4. **`DefaultBodyLimit` 分域隔离（32 MiB vs 64 MiB）**
   - MCP 层当前外层挂载了 `DefaultBodyLimit::max(32 MiB)`，而 `h5i` 的图片编辑/音频转写接口 `media::routes()` 需要 `64 MiB`。
   - 合并装配时将 `32 MiB` 限制仅作用域在 MCP 路由层，避免覆盖 `llm-server` 媒体上传的 `64 MiB` 限制。
5. **进程级初始化顺序（`tracing` 单次初始化 & 环境变量安全）**
   - 全局只调用一次 `tracing_subscriber` 初始化（沿用 MCP 的 JSON/控制台日志 + OTel，过滤规则默认附带 `h5i_app_pg=warn`）。
   - `llm` 配置中的 `environment_variables` 写入必须在任何后台 Tokio 任务启动前于同步入口完成，避免 Rust 2024 多线程读写环境变量引发未定义行为。
6. **CSP / `X-Frame-Options` 安全头处理**
   - 若采用**路线一**（React 原生页 + 独立 `/ui`）：`ui.rs` 保持 `X-Frame-Options: DENY` 与 `frame-ancestors 'none'` 一字不动，安全级别最高。
   - 若采用**路线二**（同源 `?embed=1` 嵌入）：仅放宽为 `X-Frame-Options: SAMEORIGIN` 与 `frame-ancestors 'self'`，同步更新相关安全断言测试。

---

## 7. 部署形态总览（一套镜像，多种拓扑）

```mermaid
flowchart LR
    subgraph Client["客户端 / 浏览器"]
        Browser["浏览器管理台 (/ & /ui)"]
        MCPClient["MCP Client (/gateway/*/mcp)"]
        LLMClient["OpenAI / Anthropic SDK (/v1/*)"]
    end

    subgraph Edge["Nginx / Ingress 入口"]
        NGX["统一入口层"]
    end

    subgraph DeployA["拓扑 A：合体部署 (--mode all)"]
        ALL["bl-ai-gateway --mode all (:5235)"]
    end

    subgraph DeployB["拓扑 B：按面/按域拆分部署"]
        MCPAPI["mcpapi (:5234)"]
        MCPGW["mcpgateway (:5235)"]
        LLMAPI["llmapi (:4001)"]
        LLMGW["llmgateway (:4000)"]
    end

    subgraph Infra["共享基础设施"]
        PG["PostgreSQL (public + h5i_gateway)"]
        RD["Redis (DB 6 MCP / DB 7 LLM Cache)"]
    end

    Browser --> NGX
    MCPClient --> NGX
    LLMClient --> NGX
    NGX -.合体模式.-> ALL
    NGX -.拆分模式.-> MCPAPI
    NGX -.拆分模式.-> MCPGW
    NGX -.拆分模式.-> LLMAPI
    NGX -.拆分模式.-> LLMGW
    ALL --> PG
    ALL --> RD
    MCPAPI --> PG
    MCPGW --> PG
    MCPGW --> RD
    LLMAPI --> PG
    LLMGW --> PG
    LLMGW --> RD
```

---

## 8. 分阶段实施路线图

### Phase 1 — 统一 Workspace 与依赖收口
- 在 `bl-ai-gateway` 分支迁入 `llm-kernel`、`llm-providers`、`llm-server`、`llm-bench`、`proofs/`、`h5i-app.toml`、`.h5i-tests/`。
- 将原 `mcp-apiserver` / `mcp-gateway-bin` 对齐整理为 `mcp-api` / `gateway-bin`（产出单一二进制 `bl-ai-gateway`）。
- 统一 Workspace 依赖（`tokio 1.54`、`reqwest 0.13.5`、`aws-lc-rs 1.18`、`redis 1.x`、`sha2 0.11`）。
- 验证：`cargo test --workspace` 全量通过（MCP 原有 45 项 + `h5i` 全套单元/集成测试含 `tests/ui.rs`）。

### Phase 2 — 2 × 2 模式装配、统一配置与迁移
- 实现 `EnabledModules`（支持 `all`、`mcp`、`mcpgateway`、`mcpapi`、`llm`、`llmgateway`、`llmapi` 及逗号组合，按需兼容旧别名）。
- 拆分 `llm-server` 为 `gateway_router()` 与 `api_router()`，实现 `llmapi` 上游 Provider 密钥隔离与管理员 JWT 桥接。
- 实现统一 `gateway.yaml` 解析（同时兼容原生 LiteLLM `config.yaml`）与统一 `migrate up`（`public` + `h5i_gateway`）。
- 补齐 6 项避坑防护（`serve_spa_fallback` 排除、MCP 保留前缀校验、`DefaultBodyLimit` 隔离、单次 `tracing` 初始化、`env` 时序）。
- 新增合体集成测试 `unified_suite.rs`：单端口同时验证 MCP + LLM + `/ui` + JWT 桥接 + 404 隔离 + 64 MiB 上传。

### Phase 3 — 前端一体化交付
- 按最终拍板路线（路线一 React 统一重写 LLM 6 页 + 保留原版 `/ui`，或路线二 `?embed=1` 嵌入）完成前端整合与一次登录打通。
- 更新 `deploy/docker/nginx.conf`（全路由代理 + 流式禁缓冲）并完成真实浏览器端到端回归（包含 Playground 流式输出、Keys/Teams/Spend CRUD、MCP 配置与调试）。

### Phase 4 — Docker Compose / K8s 部署与实机验证
- 提供一套统一镜像 + 两种 Compose 编排（合体单容器 `--mode all` 与拆分多容器模板）。
- 在测试服务器部署验证合体与拆分两种形态，完成功能冒烟、`/ui` 全功能走查及高并发压测回归。

---

## 9. 动手编码前待确认的 3 项拍板决策

| 编号 | 决策项 | 候选项 | 当前倾向 |
| --- | --- | --- | --- |
| **D1** | 前端融合路线 | 路线一（React 统一实现 LLM 6 个管理页 + 后端保留原版 `/ui` 完美运行） vs 路线二（`h5i` 原版 UI 加 `?embed=1` 嵌入 `web/`） | **路线一**（视觉与体验 100% 一体，同时原版 `/ui` 零降级保留） |
| **D2** | 二进制与镜像命名 | 统一为 `bl-ai-gateway` vs 沿用 `bl-mcp-gateway` | **`bl-ai-gateway`**（与分支名及双域定位一致） |
| **D3** | 旧 `--mode` 参数兼容 | 彻底仅用新名称（`all`/`mcp`/`mcpgateway`/`mcpapi`/`llm`/`llmgateway`/`llmapi`） vs 保留 `allinone`/`gateway`/`apiserver` 过渡别名并打 deprecation 警告 | **保留过渡别名 + 打警告**（平稳升级现有部署脚本） |
