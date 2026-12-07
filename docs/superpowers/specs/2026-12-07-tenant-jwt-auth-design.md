# 按租户绑定的数据面 JWT 鉴权与 Claims 透传设计规范

- **日期**：2026-12-07
- **适用仓库**：`/Users/fangqq/Code/bl-mcp-gateway`（Rust 后端）与 `/Users/fangqq/Code/unla/web`（管理后台前端）
- **状态**：待评审

---

## 1. 背景与目标

当前系统具备两类鉴权能力：
1. **控制面 `/api/*`**：全局共享单一 `jwt.secret_key`（用于管理后台用户登录）。
2. **数据面 `/:prefix/{mcp,sse,message}`**：内置 OAuth2 服务器（全局共享 Opaque Token，依赖内存或 Redis 查表，不带业务 Claims）。

在多租户业务集成场景下，各租户的业务后端或自研 Agent 希望直接用**各自租户独立的 `jwt_secret_key`** 签发无状态 JWT（Payload 携带任意业务 Claims，如 `user_id`、`tenant`、`org.id`、`scopes` 等）调用该租户下的 MCP 端点，由网关完成**租户级密码学隔离验签**，并让配置者在 **MCP 工具与上游 MCP 服务的 Header / Env 模板**中自由映射 `.Request.Claims.<字段>` 透传给下游 REST API 和下游 MCP 服务（STDIO / SSE / Streamable HTTP）。

### 明确边界（Non-Goals）
- **不改变控制面 `/api/*` 鉴权**：管理后台登录继续使用全局 `apiserver.yaml` 的 `jwt.secret_key`。
- **本期仅支持对称 HMAC 算法族（`HS256` / `HS384` / `HS512`）**：不引入非对称 PEM 公钥（`RS*`/`ES*`）或 JWKS 拉取。
- **不在租户表存放业务 Header 映射**：租户仅维护安全密钥 `jwt_secret_key`；字段到 Header / Env 的映射统一配置在 MCP 配置的 `tools[].headers`、`mcpServers[].headers`、`mcpServers[].env` 中。

---

## 2. 架构与数据模型

### 2.1 数据库与租户模型（`crates/mcp-apiserver/src/auth_store.rs`）

1. **`tenants` 表扩展**：
   - 新增可空列：`jwt_secret_key TEXT NULL`。
   - `AuthDb::migrate()` 在建表时包含该列，并在建表后执行幂等 `ALTER TABLE tenants ADD COLUMN jwt_secret_key TEXT NULL`（容错已存在列），确保直连既有 SQLite / PostgreSQL / MySQL（含既有 Go Unla 库）零破坏平滑升级。
2. **`TenantRecord` DTO**：
   - 内部持有 `#[serde(skip_serializing)] pub jwt_secret_key: String`（对外 API JSON **永不序列化明文密钥**）。
   - 对外新增计算/序列化字段 `#[serde(rename = "hasJwtSecret")] pub has_jwt_secret: bool`（当 `!jwt_secret_key.trim().is_empty()` 时为 `true`）。
   - 提供内部方法 `AuthStore::list_tenant_jwt_secrets(&self) -> HashMap<String, String>`，仅返回 `is_active == true` 且 `jwt_secret_key` 非空的 `tenant_name -> jwt_secret_key` 映射（停用租户自动撤销其数据面 JWT 验签资格）。
3. **控制面租户 API（`crates/mcp-apiserver/src/router.rs`）**：
   - `POST /api/auth/tenants`：请求体新增可选 `jwtSecretKey: Option<String>`（trim 后非空即保存）。
   - `PUT /api/auth/tenants`：请求体新增可选 `jwtSecretKey: Option<String>`：
     - 未传（`None`）：保留原密钥不变；
     - 传空串（`Some("")`）：清空该租户密钥（关闭默认 JWT 验签）；
     - 传非空串（`Some(val)`）：更新为新密钥（trim 后写入）。
   - `GET /api/auth/tenants` / `GET /api/auth/tenants/{name}`：仅返回 `hasJwtSecret: bool`，不返回明文 `jwtSecretKey`。
   - `create_tenant`、`update_tenant`、`delete_tenant` 成功后，立即触发租户密钥快照热刷新并通过已配置的 `ReloadNotifier` 广播重载事件（复用 `notify_update(None)`，避免在通知载荷中携带任何密钥明文）。

### 2.2 数据面无锁租户密钥快照（`crates/mcp-store/src/tenant_auth.rs`）

1. **`TenantAuthState`（无锁热更新）**：
   - 内部封装 `tokio::sync::watch::Sender<Arc<HashMap<String, String>>>`（与 `HotState` 设计一致）。
   - 读路径 `get_secret(tenant: &str) -> Option<String>` 为 O(1) 无锁快照读取，零 DB IO。
   - 写路径 `reload(map: HashMap<String, String>)` 原子替换快照，请求处理期间不会阻塞。
2. **多部署模式加载器（`TenantSecretLoader`）**：
   - 定义异步 Trait `TenantSecretLoader: Send + Sync`（单方法 `load_secrets() -> BoxFuture<Result<HashMap<String, String>, String>>`）：
     - **DB 模式**（`allinone` 与独立 `gateway` 均可用，只要配置了数据库）：轻量化只读查询 `tenants` 表的 `(name, is_active, jwt_secret_key)`（若表尚不存在或列未迁移则容错返回空表，不阻断纯 Gateway 启动）；
     - **无 DB 内存模式**（`allinone --config-dir`）：直接读取内存 `AuthStore::list_tenant_jwt_secrets()`。
   - **刷新触发点**（`crates/mcp-gateway-bin/src/lib.rs`）：
     - 启动初始化；
     - 控制面 `create_tenant` / `update_tenant` / `delete_tenant` 后立即刷新本机并通知远端；
     - 网关收到 `ReloadNotifier` 事件（Redis Streams / Signal SIGHUP / API `POST /_reload`）或 `reload_interval` 周期兜底刷新时，同步刷新 `HotState` 与 `TenantAuthState`。

### 2.3 MCP 配置与模板上下文

1. **`MCPServerConfig` 扩展（`crates/mcp-config/src/mcp.rs`）**：
   - 新增可选字段：
     ```rust
     #[serde(
         default,
         deserialize_with = "deserialize_string_map",
         skip_serializing_if = "BTreeMap::is_empty"
     )]
     pub headers: BTreeMap<String, String>,
     ```
   - 保持对历史 YAML/JSON 100% 向后兼容（缺省为空 Map，序列化时为空省略）。
2. **`RequestWrapper` 与模板变量（`crates/mcp-template/src/context.rs`）**：
   - `RequestWrapper` 新增：
     ```rust
     #[serde(default)]
     pub claims: BTreeMap<String, Value>,
     #[serde(default)]
     pub jwt_verified: bool,
     ```
   - `RequestWrapper::merge(&self, live: &RequestWrapper)`：
     - 当 `live.jwt_verified` 为 `true`（本次请求重新通过了 JWT 验签）时，用 `live.claims` **完整替换** `merged.claims` 并置 `merged.jwt_verified = true`（防止旧请求的 Claim 残留）；
     - 否则保留 `self.claims` 与 `self.jwt_verified`（支持 Legacy SSE 建连时已验签的会话在 `/message` 未重传 Token 时延续生效）。
   - `TemplateContext::to_root_value()` 在 `Request` 对象中新增 `"Claims": Value::Object(...)`，模板中通过如下方式访问：
     - 标量字段：`{{ .Request.Claims.user_id }}`、`{{ .Request.Claims.tenant }}`
     - 嵌套字段：`{{ .Request.Claims.org.id }}`
     - 数组/函数处理：`{{ .Request.Claims.scopes | join "," }}`、`{{ safeGetOr .Request.Claims "role" "guest" }}`
     - 未鉴权路由或缺失字段：安全渲染为空字符串，不抛 500 错。

---

## 3. 数据面鉴权与透传流程

### 3.1 鉴权策略决策矩阵（`crates/mcp-core/src/router.rs`）

对于任意命中 `ResolvedEndpoint`（所属租户 `ep.tenant`，路由配置 `ep.auth_mode`）的非 `OPTIONS` 请求：

| `routers[].auth.mode` | 租户 `jwt_secret_key` 状态 | 行为 |
| --- | --- | --- |
| `"oauth2"` | 任意 | 走现有内置 OAuth2 Bearer 校验（不变） |
| `"none"` | 任意 | 显式跳过鉴权，直接放行，`Request.Claims = {}` |
| `"jwt"` | 已配置非空密钥 | 强制按该租户密钥进行 JWT 验签 |
| `"jwt"` | 未配置或为空 | **Fail-Closed**：直接返回 `401 Unauthorized` |
| 缺省（未设置） | 已配置非空密钥 | **自动启用**：强制按该租户密钥进行 JWT 验签 |
| 缺省（未设置） | 未配置或为空 | 维持原有公开行为直接放行，`Request.Claims = {}` |

> **CORS 预检**：`OPTIONS` 预检请求继续在鉴权之前返回 `204` 并附带路由 CORS 头；鉴权失败的 `401` 响应同样附带路由 CORS 头，保证浏览器端正确读取 401 状态。

### 3.2 JWT 验签实现（`crates/mcp-core/src/jwt.rs`）

基于 workspace 已有的 `aws-lc-rs::hmac` + `base64` + `serde_json` + `chrono` 实现独立模块（零新增外部依赖）：

1. **Token 提取**：
   - 优先从请求头 `Authorization: Bearer <token>` 提取（大小写不敏感匹配 `Bearer ` 前缀）；
   - 针对 `GET /:prefix/sse`（浏览器 `EventSource` 无法自定义 Header 场景），若 `Authorization` 缺失则回退读取 Query 参数 `token` 或 `access_token`。
2. **格式与算法解析**：
   - 拆分为 `header.payload.signature` 三段（非三段返回错误）。
   - Base64URL 解码 Header JSON，提取 `alg` 字符串并映射至对应 HMAC 算法：
     - `"HS256"` → `hmac::HMAC_SHA256`
     - `"HS384"` → `hmac::HMAC_SHA384`
     - `"HS512"` → `hmac::HMAC_SHA512`
     - 其余任意值（包括 `"none"`、`"RS256"`、缺失 `alg`）→ 直接拒绝（返回 `invalid signing algorithm`）。
3. **签名验证**：
   - 使用当前路由所属租户的 `jwt_secret_key` 字节构造 `hmac::Key`，对 `"{header}.{payload}"` 进行恒定时间签名校验。
4. **Payload 解析与标准时间声明校验**：
   - Base64URL 解码 Payload 为 `serde_json::Value`，要求顶层必须为 JSON Object。
   - 若存在数字类型 `exp`：校验 `now <= exp`（支持整数或浮点 UNIX 时间戳，超时返回 `token has expired`）。
   - 若存在数字类型 `nbf`：校验 `now >= nbf`（未到生效时间返回 `token is not valid yet`）。
   - 校验通过后，将整个 JSON Object 的全部键值对转为 `BTreeMap<String, Value>` 注入 `RequestWrapper.claims`。
5. **Legacy SSE 会话一致性**：
   - `GET /:prefix/sse` 建连通过租户 JWT 验签后，将已验证的 `claims` 与 `jwt_verified = true` 随 `RequestWrapper` 存入 `SessionStore`；
   - `POST /:prefix/message?sessionId=...` 若命中租户 JWT 策略：
     - 携带了 `Authorization: Bearer <token>`：重新执行租户 JWT 验签并刷新本次请求的 `claims`（验签失败返回 `401`）；
     - 未携带 `Authorization` 头：检查该 `sessionId` 已持久化会话的 `request_info.jwt_verified == true` 且会话前缀匹配（即使 JWT Payload 为空对象 `{}` 也能正确放行，而密钥启用前创建的未验签旧会话会被拒绝），否则返回 `401`。

### 3.3 下游透传与防伪造机制

1. **REST API 工具（`crates/mcp-core/src/executor.rs`）**：
   - `tools[].headers`、`endpoint`、`requestBody`、`servers[].config` 均可直接写 `{{ .Request.Claims.<字段> }}`。
   - **防伪造保护**：在组装下游 `HeaderMap` 时，任何在 `tool.headers` 中声明过的 Header 名，即使模板渲染为空字符串，也必须**先从透传头集合中移除客户端传入的同名 Header**，再写入模板渲染结果（非空时写入），彻底杜绝客户端伪造 `X-User-Id` 等身份头绕过空 Claim。
2. **上游 HTTP / SSE MCP 服务（`crates/mcp-core/src/executor.rs`）**：
   - `proxy_mcp_streamable_with_request` 与 `proxy_mcp_sse_with_request` 接收 `&MCPServerConfig`（含 `headers`）和 `Option<&RequestWrapper>`。
   - 在 `build_proxy_forward_headers` 之后，针对 `mcp_server.headers` 逐项执行模板渲染（上下文包含 `.Request.Headers`、`.Request.Query`、`.Request.Cookies`、`.Request.Claims`）：
     - 先 `out.remove(header_name)` 剥离客户端可能伪造的同名头；
     - 渲染结果非空时再插入 `out.insert(header_name, rendered_value)`。
   - `CapabilitiesCache` 后台刷新上游能力时无入站用户请求（`incoming_req = None`），此时 `mcp_server.headers` 用空 `RequestWrapper` 渲染（固定头如 `X-Api-Key` 仍照常发送，依赖 `.Request.Claims` 的头渲染为空并跳过）。
3. **上游 STDIO MCP 服务（`crates/mcp-core/src/stdio.rs`）**：
   - `mcpServers[].env` 支持 `{{ .Request.Claims.<字段> }}`；
   - 现有 `env_uses_request_context` 检测 `".Request"` 字符串会自动命中 `.Request.Claims`，自动走请求级隔离进程渲染环境变量，不同用户的 Claims 绝对不共享进程。

### 3.4 错误响应格式

数据面 JWT 鉴权失败统一返回：
- **HTTP Status**：`401 Unauthorized`
- **Response Header**：`WWW-Authenticate: Bearer realm="JWT", error="invalid_token", error_description="<reason>"`
- **Response Body**：
  ```json
  {
    "error": "invalid_token",
    "error_description": "<具体原因，如 Missing authorization token / Invalid JWT signature / Token has expired>"
  }
  ```

---

## 4. 前端管理界面改造（`/Users/fangqq/Code/unla/web`）

1. **租户管理（`src/pages/users/tenant-management.tsx`、`src/types/user.ts`、`src/services/api.ts`、`src/i18n/locales/{en,zh}.json`）**：
   - `Tenant` 类型新增 `hasJwtSecret?: boolean`；`CreateTenantForm` / `UpdateTenantForm` 新增 `jwtSecretKey?: string`。
   - 租户列表新增「JWT 鉴权」列，展示 `已启用`（绿色标签）/ `未启用`（灰色标签）。
   - **新建租户弹窗**：新增可选密码输入框 `JWT Secret Key` + 「随机生成（32 字节）」按钮 + 显示/隐藏切换按钮。
   - **编辑租户弹窗**：
     - 显示当前状态（已设置 / 未设置）；
     - 密码输入框留空表示**保持原密钥不变**（提交时不传 `jwtSecretKey` 字段）；
     - 附带「随机生成」按钮，以及在已设置状态下提供「清除密钥」按钮/开关（勾选后提交 `jwtSecretKey: ""`）。
2. **路由认证模式（`src/pages/gateway/components/RouterConfig.tsx`、`src/types/gateway.ts`）**：
   - 将 `router.auth.mode` 下拉框从硬编码的 `['oauth2']` 扩展为支持 `oauth2`、`jwt`、`none` 三个选项，并与开关联动正确读写 `router.auth.mode`。
3. **上游 MCP 服务 Headers 配置（`src/pages/gateway/components/MCPServersConfig.tsx`、`src/types/gateway.ts`）**：
   - `MCPServerConfig` 类型新增可选 `headers?: Record<string, string>`。
   - 当 `server.type` 为 `sse` 或 `streamable-http` 时，展示与 `ToolsConfig.tsx` 风格一致的 **Headers** Key-Value 配置区，支持新增/修改/删除 Header 名与模板值，并提供提示示例 `{{ .Request.Claims.user_id }}`。
   - 在 `ToolsConfig.tsx` 的 Header 值输入框中补充 `{{ .Request.Claims.user_id }}` 占位提示。
4. **前端构建**：执行 `npm run build` 生成最新 `unla/web/dist`，确保 `--web-dir` 托管生效。

---

## 5. 测试与验证计划

1. **`mcp-template` 测试**：验证 `.Request.Claims` 标量、嵌套对象、数组 `join`、`safeGetOr`、缺失字段容错，以及 `RequestWrapper::merge` 中 `claims` 替换与 SSE 延续语义。
2. **`mcp-core` 测试**：
   - `HS256` / `HS384` / `HS512` 正常验签与任意自定义 Claims 提取；
   - 拒绝 `alg: none`、未知算法、错密钥、篡改载荷、过期 `exp`、未来 `nbf`；
   - 多租户隔离（租户 A Token 无法访问租户 B 路由）；
   - 鉴权决策矩阵：`auth.mode` 缺省（有密钥拦截 / 无密钥放行）、`auth.mode: none` 跳过、`auth.mode: jwt` 无密钥租户 Fail-Closed 401、`auth.mode: oauth2` 不受影响；
   - Claims 透传与防伪造：
     - REST API 工具（`tools[].headers` 渲染 `.Request.Claims.*` 且覆盖客户端伪造的同名头，空渲染时也清除伪造头）；
     - 上游 Streamable HTTP / SSE MCP 服务（`mcpServers[].headers` 渲染 `.Request.Claims.*` 且覆盖伪造头）；
     - 上游 STDIO MCP 服务（`mcpServers[].env` 渲染 `.Request.Claims.*` 且请求级隔离）；
     - Legacy SSE（`/sse?token=...` 与 `/sse` Bearer 头建连 + `/message` 延续/刷新 Claims）。
3. **`mcp-apiserver` + `mcp-gateway-bin` 测试**：
   - `POST/PUT/GET /api/auth/tenants` 的 `jwtSecretKey` 写入、留空保持、传空串清除与 `hasJwtSecret` 脱敏返回；
   - SQLite 持久化、既有表自动补列迁移、停用租户自动失效；
   - 修改租户密钥后 `TenantAuthState` 秒级热更新（旧密钥立即 401，新密钥立即 200）。
4. **全量回归**：
   - `cargo test --workspace --offline` 全部通过、0 警告；
   - `unla/web` `npm run build` 构建通过；
   - 重启 `bl-mcp-gateway` 服务后，24 场景黑盒 E2E 全量回归通过。
