# 按租户绑定的数据面 JWT 鉴权与 Claims 透传实施计划

> **针对智能体工作者：** 按任务顺序依次实施本计划，遵循 TDD 与最小改动原则，使用复选框 (`- [ ]`) 追踪进度。

**目标：** 为 `bl-mcp-gateway` 增加按租户绑定的数据面 JWT（`HS256`/`HS384`/`HS512`）验签能力，将验签后的任意 Payload Claims 暴露为模板变量 `.Request.Claims.*` 并支持在 REST 工具、上游 HTTP/SSE MCP 服务（新增 `mcpServers[].headers`）及上游 STDIO MCP 服务（`mcpServers[].env`）中自由配置防伪造透传，同时在 `unla/web` 补齐租户密钥与路由/Header 可视化配置。

**架构：** 在 `tenants` 表扩展可空列 `jwt_secret_key`（对外仅返回 `hasJwtSecret`），由 `mcp-store` 提供与 `HotState` 同款的无锁 `TenantAuthState` 快照并复用 `ReloadNotifier` 跨副本热更新；数据面在 `mcp-core` 按租户密钥本地验签并把 Claims 写入 `RequestWrapper.claims` 与 `jwt_verified`，由 `executor.rs` / `stdio.rs` 渲染模板并在写入前剥离客户端伪造的同名 Header。

**技术栈：** Rust 2024、`axum 0.8`、`aws-lc-rs 1.18`、`sea-orm 1.1`、`tokio::sync::watch`、React + TypeScript + HeroUI + Vite（`unla/web`）。

---

## 文件改动清单

- **修改**：`crates/mcp-config/src/mcp.rs`（`MCPServerConfig.headers`）
- **修改**：`crates/mcp-template/src/context.rs`（`RequestWrapper.claims`、`jwt_verified`、`TemplateContext::to_root_value`）
- **创建**：`crates/mcp-store/src/tenant_auth.rs`（`TenantAuthState`、`TenantSecretLoader`、`DbTenantSecretLoader`）
- **修改**：`crates/mcp-store/src/lib.rs`
- **修改**：`crates/mcp-core/Cargo.toml`（添加 `aws-lc-rs.workspace = true`）
- **创建**：`crates/mcp-core/src/jwt.rs`（`HS256`/`HS384`/`HS512` 验签 + `exp`/`nbf` 校验）
- **修改**：`crates/mcp-core/src/lib.rs`、`crates/mcp-core/src/executor.rs`、`crates/mcp-core/src/router.rs`
- **修改**：`crates/mcp-apiserver/src/auth_store.rs`、`crates/mcp-apiserver/src/router.rs`、`crates/mcp-apiserver/src/capabilities.rs`
- **修改**：`crates/mcp-gateway-bin/src/lib.rs`
- **修改**：`/Users/fangqq/Code/unla/web/src/types/{user.ts,gateway.ts}`、`src/services/api.ts`、`src/i18n/locales/{en.json,zh.json}`、`src/pages/users/tenant-management.tsx`、`src/pages/gateway/components/{RouterConfig.tsx,MCPServersConfig.tsx,ToolsConfig.tsx}`
- **测试**：`crates/mcp-template/tests/template_suite.rs`、`crates/mcp-store/tests/store_suite.rs`、`crates/mcp-core/tests/{gateway_suite.rs,phase3_stdio_oauth.rs}`、`crates/mcp-apiserver/tests/apiserver_suite.rs`、`crates/mcp-gateway-bin/tests/allinone_suite.rs`

---

### 任务 1：`mcp-config` 扩展 `MCPServerConfig.headers` 与 `mcp-template` 暴露 `.Request.Claims`

**文件：**
- 修改：`crates/mcp-config/src/mcp.rs`
- 修改：`crates/mcp-template/src/context.rs`
- 测试：`crates/mcp-template/tests/template_suite.rs`、`crates/mcp-config/tests/config_suite.rs`

- [ ] **步骤 1**：在 `MCPServerConfig` 中新增 `#[serde(default, deserialize_with = "deserialize_string_map", skip_serializing_if = "BTreeMap::is_empty")] pub headers: BTreeMap<String, String>`。
- [ ] **步骤 2**：在 `RequestWrapper` 中新增 `#[serde(default)] pub claims: BTreeMap<String, Value>` 与 `#[serde(default)] pub jwt_verified: bool`；更新 `RequestWrapper::merge`（当 `live.jwt_verified` 为 `true` 时替换 `claims` 并保留 `true`，否则延续 `self.claims` / `self.jwt_verified`）；在 `TemplateContext::to_root_value` 的 `Request` 中插入 `"Claims"`。
- [ ] **步骤 3**：在 `crates/mcp-template/tests/template_suite.rs` 增加 `.Request.Claims`（标量、嵌套对象、数组 `join`、`safeGetOr` 及 `merge` 语义）测试；在 `crates/mcp-config/tests/config_suite.rs` 验证 `mcpServers[].headers` YAML 反序列化。
- [ ] **步骤 4**：运行 `cargo test -p mcp-config -p mcp-template --offline`，确认全部通过。

---

### 任务 2：`mcp-store` 新增无锁 `TenantAuthState` 与 DB 租户密钥加载器

**文件：**
- 创建：`crates/mcp-store/src/tenant_auth.rs`
- 修改：`crates/mcp-store/src/lib.rs`
- 测试：`crates/mcp-store/tests/store_suite.rs`

- [ ] **步骤 1**：创建 `crates/mcp-store/src/tenant_auth.rs`：
  - `TenantAuthState`（封装 `Arc<watch::Sender<Arc<HashMap<String, String>>>>`，提供 `new`/`default`/`reload`/`get_secret`/`snapshot`）。
  - `TenantSecretLoader` 异步 trait（`load_secrets(&self) -> BoxFuture<'_, Result<HashMap<String, String>, String>>`）。
  - `DbTenantSecretLoader`（基于 SeaORM `DatabaseConnection` 查询 `tenants` 表的 `name`, `is_active`, `jwt_secret_key`；对未建表/缺列容错返回空表，仅返回 `is_active` 且非空密钥）。
- [ ] **步骤 2**：在 `crates/mcp-store/src/lib.rs` 导出 `pub mod tenant_auth;`。
- [ ] **步骤 3**：在 `crates/mcp-store/tests/store_suite.rs` 添加 `TenantAuthState` 无锁重载与 `DbTenantSecretLoader` 测试。
- [ ] **步骤 4**：运行 `cargo test -p mcp-store --offline`，确认通过。

---

### 任务 3：`mcp-core` 新增多算法 HMAC JWT 验签模块与下游防伪造 Header 渲染

**文件：**
- 修改：`crates/mcp-core/Cargo.toml`
- 创建：`crates/mcp-core/src/jwt.rs`
- 修改：`crates/mcp-core/src/lib.rs`
- 修改：`crates/mcp-core/src/executor.rs`

- [ ] **步骤 1**：在 `crates/mcp-core/Cargo.toml` 添加 `aws-lc-rs.workspace = true`。
- [ ] **步骤 2**：创建 `crates/mcp-core/src/jwt.rs`，实现 `verify_tenant_jwt(token: &str, secret: &[u8]) -> Result<BTreeMap<String, Value>, String>`：
  - 校验 3 段格式；
  - 解析 Header `alg` 仅接受 `HS256`/`HS384`/`HS512`（拒绝 `none` / `RS256` / 未知值）；
  - 使用对应 `aws_lc_rs::hmac::Algorithm` 校验签名；
  - 解码 Payload 为 JSON Object，校验可选数字型 `exp`（`now <= exp`）与 `nbf`（`now >= nbf`），返回全量 `BTreeMap<String, Value>`。
- [ ] **步骤 3**：在 `crates/mcp-core/src/executor.rs`：
  - `execute_rest_tool`：对 `tool.headers` 中声明的每个 Header，先 `headers.remove(&hn)` 清除客户端伪造的同名头，再仅当渲染值非空时插入。
  - `build_proxy_forward_headers`：新增 `configured_headers: Option<&BTreeMap<String, String>>` 参数，使用 `TemplateContext`（填入 `incoming_req`）逐项渲染 `configured_headers`，先 `out.remove(&hn)` 剥离伪造头，渲染非空时写入；提供 `proxy_mcp_streamable_with_headers` 与 `proxy_mcp_sse_with_headers`，并保证 SSE 代理的 `POST /message` 同样携带 `fwd_headers`。
- [ ] **步骤 4**：确认 `cargo check -p mcp-core --offline` 编译无警告。

---

### 任务 4：`mcp-core` 路由层集成租户 JWT 鉴权决策矩阵与 `capabilities.rs` 对接

**文件：**
- 修改：`crates/mcp-core/src/router.rs`
- 修改：`crates/mcp-apiserver/src/capabilities.rs`
- 测试：`crates/mcp-core/tests/gateway_suite.rs`、`crates/mcp-core/tests/phase3_stdio_oauth.rs`

- [ ] **步骤 1**：在 `GatewayAppState` 增加 `pub tenant_auth: TenantAuthState` 字段及 `.with_tenant_auth(...)` 链式方法。
- [ ] **步骤 2**：在 `dispatch_mcp` 中实现完整鉴权决策矩阵：
  - `oauth2` → OAuth2 校验；
  - `none` → 跳过；
  - `jwt` → 必须存在租户密钥并验签（缺失密钥返回 401）；
  - 缺省 → 若租户有密钥则验签，否则放行。
  - Token 提取支持 `Authorization: Bearer <token>`（不区分 `Bearer` 大小写），以及 `GET /:prefix/sse` 的 `?token=` / `?access_token=` 回退；
  - `POST /:prefix/message` 若携带 `Authorization` 头则重验并更新当次 `claims`，未携带时检查持久化会话 `request_info.jwt_verified && prefix == ep.prefix`；
  - 验签通过后将 `(claims, true)` 写入 `build_request_wrapper_with_jwt`；
  - `call_proxy_upstream` 将 `&ms.headers` 传入 `proxy_mcp_sse_with_headers` / `proxy_mcp_streamable_with_headers`。
- [ ] **步骤 3**：更新 `crates/mcp-apiserver/src/capabilities.rs` 在探测上游 SSE/Streamable HTTP 能力时传入 `&ms.headers`。
- [ ] **步骤 4**：在 `crates/mcp-core/tests/gateway_suite.rs` 与 `phase3_stdio_oauth.rs` 编写全场景测试（HS256/384/512、拒绝 `alg:none`/过期/跨租户、`none`/`jwt` 覆盖、防伪造覆盖与空渲染剥离、REST + Streamable HTTP MCP + SSE MCP + STDIO MCP Claims 透传、Legacy SSE `/sse` + `/message`）。
- [ ] **步骤 5**：运行 `cargo test -p mcp-core --offline`，确认全部通过。

---

### 任务 5：`mcp-apiserver` 与 `mcp-gateway-bin` 租户密钥管理与热重载联动

**文件：**
- 修改：`crates/mcp-apiserver/src/auth_store.rs`
- 修改：`crates/mcp-apiserver/src/router.rs`
- 修改：`crates/mcp-gateway-bin/src/lib.rs`
- 测试：`crates/mcp-apiserver/tests/apiserver_suite.rs`、`crates/mcp-gateway-bin/tests/allinone_suite.rs`

- [ ] **步骤 1**：在 `auth_store.rs` 的 `tenant_entity::Model` 与 `AuthDb::migrate()` 中新增 `jwt_secret_key`（含幂等 `ALTER TABLE ADD COLUMN`），`TenantRecord` 增加隐藏明文 `jwt_secret_key` 与对外字段 `has_jwt_secret: bool`；更新 `create_tenant`/`update_tenant`（支持 `None` 保持、`Some("")` 清空、`Some(val)` 更新）并实现 `list_tenant_jwt_secrets()`（仅激活租户）。
- [ ] **步骤 2**：在 `crates/mcp-apiserver/src/router.rs` 的 `ApiState` 增加 `pub tenant_auth: TenantAuthState`；`CreateTenantReq` / `UpdateTenantReq` 接受 `jwtSecretKey: Option<String>`；租户增删改后刷新 `st.tenant_auth` 并触发 `st.notifier.notify_update(None)`。
- [ ] **步骤 3**：在 `crates/mcp-gateway-bin/src/lib.rs` 装配 `TenantAuthState`（启动初始加载 + 注入 `GatewayAppState` 与 `ApiState` + 接入 `Notifier`/`SIGHUP`/`POST /_reload`/独立重载端口/周期刷新）。
- [ ] **步骤 4**：在 `apiserver_suite.rs` 和 `allinone_suite.rs` 添加端到端测试（租户创建/编辑/脱敏/清除/停用 + 密钥热轮换立即生效 + 既有 SQLite 自动加列迁移）。
- [ ] **步骤 5**：运行 `cargo test --workspace --offline`，确认全部通过且 0 警告。

---

### 任务 6：前端 `unla/web` 租户密钥与路由/MCP Headers 界面改造

**文件：**
- 修改：`/Users/fangqq/Code/unla/web/src/types/user.ts`、`src/types/gateway.ts`
- 修改：`/Users/fangqq/Code/unla/web/src/services/api.ts`
- 修改：`/Users/fangqq/Code/unla/web/src/i18n/locales/en.json`、`src/i18n/locales/zh.json`
- 修改：`/Users/fangqq/Code/unla/web/src/pages/users/tenant-management.tsx`
- 修改：`/Users/fangqq/Code/unla/web/src/pages/gateway/components/RouterConfig.tsx`
- 修改：`/Users/fangqq/Code/unla/web/src/pages/gateway/components/MCPServersConfig.tsx`
- 修改：`/Users/fangqq/Code/unla/web/src/pages/gateway/components/ToolsConfig.tsx`

- [ ] **步骤 1**：更新 TypeScript 类型（`Tenant.hasJwtSecret`、`CreateTenantForm.jwtSecretKey`、`UpdateTenantForm.jwtSecretKey`、`MCPServerConfig.headers`）与 `api.ts`（`createTenant`/`updateTenant` 传递可选 `jwtSecretKey`）及中英文字典。
- [ ] **步骤 2**：更新 `tenant-management.tsx`：列表增加「JWT 鉴权」状态列；新建弹窗增加 `JWT Secret Key` 密码框 + 一键生成 32 字节密钥 + 显示/隐藏切换；编辑弹窗支持留空保持、重新设置/随机生成、以及已启用时的“清除密钥”开关。
- [ ] **步骤 3**：更新 `RouterConfig.tsx` 解锁认证模式下拉框，提供 `oauth2`、`jwt`、`none` 三个选项。
- [ ] **步骤 4**：更新 `MCPServersConfig.tsx` 为 `sse` / `streamable-http` 类型新增 Headers Key-Value 编辑器（支持 `{{ .Request.Claims.user_id }}` 提示）；更新 `ToolsConfig.tsx` Header 值占位提示。
- [ ] **步骤 5**：在 `/Users/fangqq/Code/unla/web` 运行 `npm run build`，验证 TypeScript 检查与生产构建通过。

---

### 任务 7：文档同步、二进制重建、服务重启与全量 E2E 验证

**文件：**
- 修改：`docs/ARCHITECTURE.md`、`docs/USAGE.md`

- [ ] **步骤 1**：更新 `docs/ARCHITECTURE.md` 与 `docs/USAGE.md` 补充按租户绑定的 JWT 鉴权、`.Request.Claims.*` 模板及 `mcpServers[].headers` 使用示例。
- [ ] **步骤 2**：运行 `cargo test --workspace --offline` 与 `cargo build --offline --bin bl-mcp-gateway`，确保 0 失败、0 警告。
- [ ] **步骤 3**：重启本地 `:5235` 守护进程，运行 24 场景黑盒 E2E（`e2e_full_backend_test.py`）并补充验证最新构建的前端托管资源与租户 JWT 实时接口。
