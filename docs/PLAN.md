# bl-mcp-gateway 分阶段实施计划 (TDD)

---

## Phase 1：`mcp-config` + `mcp-template`（配置兼容与 Go 模板引擎）
* **目标**：能够无损解析 `unla` 存量 YAML 配置，并准确求值其中的 Go `text/template` + `sprig` 表达式。
* **交付物**：
  * `crates/mcp-config`：`MCPConfig`、`RouterConfig`、`ServerConfig`、`ToolConfig`、`MCPServerConfig`、`PromptConfig`、`MCPConfigVersion`、`GatewayConfig`、`ApiServerConfig`；环境变量 `${VAR:default}` 展开；`ToToolSchema()` / `ToPromptSchema()`；配置校验器。
  * `crates/mcp-template`：词法/语法解析器 + 求值器 + `sprig` 常用函数库 + `Context` 装配。
* **TDD 验证**：使用 `unla/configs/proxy-mock-server.yaml` 与 `unla/configs/proxy-mcp-exp.yaml` 作为真实夹具，验证完整解析、ToolSchema 生成及请求/响应模板渲染。

---

## Phase 2：`mcp-store` + `mcp-core`（MCP 数据面核心协议栈）
* **目标**：跑通 REST-to-MCP、SSE（`/sse` + `/message`）、Streamable HTTP（`/mcp`）、Session 管理、ResponseHandler 链与热更新。
* **交付物**：
  * `crates/mcp-store`：Disk YAML 存储 + SQLite/PG/MySQL 统一存储抽象 + 版本管理 + Hot-reload Notifier（HTTP `/_reload`、Signal、Redis PubSub）。
  * `crates/mcp-core`：
    * MCP JSON-RPC 2.0 路由（`initialize`、`tools/list`、`tools/call`、`prompts/list`、`prompts/get`、`ping`、`notifications/initialized`）；
    * SSE & Streamable HTTP 传输层（含 `Last-Event-ID` 断线续传、`Mcp-Session-Id`）；
    * REST-to-MCP 执行器（path/query/header/cookie/body 参数装配、`reqwest` 共享池、SSRF `internalNetworkACL`、Image/Audio/Text 响应链）；
    * 上游 MCP 代理（SSE、Streamable HTTP）。

---

## Phase 3：`mcp-core` 扩展（STDIO & OAuth2）+ `mcp-apiserver`（控制面）
* **目标**：补齐 STDIO 子进程代理、内置 OAuth2 预认证，以及 100% 兼容 `unla/web` 的控制面接口。
* **交付物**：
  * `mcp-core`：`tokio::process` STDIO MCP 托管池（`onStart` / `onDemand` 策略）、内置 OAuth2（Metadata / Authorize / Token / Register / Revoke）、`toolAccess` 权限策略、`forwardConfig`。
  * `crates/mcp-apiserver`：JWT 认证中间件、Tenant/User RBAC、MCP Config CRUD & 版本激活、OpenAPI 3.0 -> MCP YAML 转换器、Capabilities 探测、Chat 调试后端。

---

## Phase 4：`mcp-gateway-bin` + `unla/web` 整包集成与压测
* **目标**：单二进制/多服务部署落盘，静态托管 `unla/web` 编译产物，完成全链路联调与性能验证。
* **交付物**：
  * `crates/mcp-gateway-bin`：支持 `allinone` / `mcp-gateway` / `apiserver` 启动模式、`TCP_NODELAY`、优雅停机、Prometheus `/metrics`、OTel 追踪。
  * 端到端集成测试：`unla/web` 前端实际连调所有 `/api/*` 与 `/mcp` 端点全绿。
