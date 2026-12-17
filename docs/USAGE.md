# bl-mcp-gateway 详细使用手册

本文档提供 `bl-mcp-gateway` 从编译启动、CLI 工具、配置文件与环境变量、MCP YAML 编写、模板语法、客户端接入到控制面 REST API 和容器化部署的完整操作指南。

---

## 1. 快速开始

### 1.1 编译与运行单元测试

要求 Rust 1.85+（Rust 2024 Edition）：

```bash
# 编译二进制
cargo build --release --bin bl-mcp-gateway

# 运行全部 6 个 crate 的单元与集成测试
cargo test --workspace
```

### 1.2 一键启动（All-In-One 模式）

```bash
./target/release/bl-mcp-gateway \
  --mode allinone \
  --host 0.0.0.0 \
  --port 5235 \
  --config-dir ./data/configs \
  --web-dir /path/to/unla/web/dist
```

启动后默认可用地址：
- **管理后台 Web UI**：`http://127.0.0.1:5235/`（默认超管账号：`admin` / `admin`）
- **控制面 API**：`http://127.0.0.1:5235/api/*`
- **健康检查**：`http://127.0.0.1:5235/healthz`、`/health_check`、`/ready`
- **Prometheus 指标**：`http://127.0.0.1:5235/metrics`
- **数据面 MCP 路由**：`http://127.0.0.1:5235/<router.prefix>/{mcp,sse,message}`

*(前后端联调开发模式：在 `unla/web` 目录运行 `VITE_DEV_API_BASE_URL=http://127.0.0.1:5235 npm run dev`，访问 `http://127.0.0.1:5173`。)*

---

## 2. 运行模式与 CLI 子命令

### 2.1 三种运行模式（`--mode`）

| 模式 | 说明 | 暴露端点 |
| --- | --- | --- |
| `allinone`（默认） | 控制面 + 数据面 + 内置 OAuth2 + 可选 SPA 同进程运行 | `/api/*`、`/:prefix/{mcp,sse,message}`、OAuth2、`/healthz`、`/metrics`、`/_reload` |
| `gateway` | 纯数据面网关（不挂载 `/api/*` 管理接口） | `/:prefix/{mcp,sse,message}`、OAuth2、`/healthz`、`/metrics`、`/_reload` |
| `apiserver` | 纯控制面管理服务（配合 `notifier` 通知远端 Gateway 热重载） | `/api/*`、`/healthz`、`/health_check`、`/ready` |

### 2.2 主服务命令行参数

```bash
bl-mcp-gateway \
  [--mode allinone|gateway|apiserver] \
  [--conf FILE] \
  [--skip-migrate] \
  [--pid FILE] \
  [--host 0.0.0.0] \
  [--port|-p 5235] \
  [--config-dir|-c DIR] \
  [--web-dir DIR] \
  [--mcp-refresh-interval 120s] \
  [--mcp-cache-ttl 5m]
```

> 优先级说明：命令行传入 `--config-dir` 时会优先使用 `DiskStore`；未传 `--config-dir` 时按 `--conf` 中的 `storage.type`（`disk`/`db`/`api`）加载，均未指定则使用内存 `MemoryStore`。

### 2.3 内置 CLI 子命令

| 子命令 | 用法与示例 | 说明 |
| --- | --- | --- |
| `version` | `bl-mcp-gateway version` | 打印当前版本号。 |
| `migrate` | `bl-mcp-gateway migrate [up\|status] [--conf FILE]` | 版本化数据库迁移：`status` 只读查看各版本（`APPLIED`/`PENDING`），`up`（默认）加 PostgreSQL/MySQL 分布式锁幂等执行全部待运行迁移并写入 `schema_migrations`。 |
| `test` | `bl-mcp-gateway test --config-dir ./data/configs` 或 `bl-mcp-gateway test --conf ./configs/mcp-gateway.yaml` | 离线加载并校验全部 MCP YAML 配置（重名、路由前缀冲突、工具引用完整性等），失败退出码非 0。 |
| `reload` | `bl-mcp-gateway reload --pid /tmp/bl-mcp-gateway.pid`（或 `--conf ./configs/mcp-gateway.yaml`） | 向运行中的网关进程发送 `SIGHUP`，触发磁盘/数据库配置与 STDIO 池无损热重载。 |
| `convert-openapi` | `bl-mcp-gateway convert-openapi spec.json --format yaml -o out.yaml --name pet --tenant default --prefix /gateway/pet` | 将 OpenAPI 3.0/3.1 或 Swagger 2.0 转换为 MCP YAML/JSON；输入传 `-` 可从 `stdin` 读取。 |
| `render-template` | `bl-mcp-gateway render-template --template '{{ .Args.name \| upper }}' --args args.json --response-body resp.json --config cfg.json` | 本地调试 Go 模板与 Sprig/Unla 函数（`--template` 可传模板字符串或文件路径）。 |
| `mock-server` | `bl-mcp-gateway mock-server --host 127.0.0.1 --port 5236` | 启动内置测试用 Mock REST 后端（支持 `POST /users`、`GET /users/email/{email}`、`PUT /users/{email}/preferences`、`POST /users/{email}/avatar`）。 |

---

## 3. 环境变量与配置文件详解

### 3.1 常用环境变量

| 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `HOST` / `PORT` / `MCP_GATEWAY_PORT` | `0.0.0.0` / `5235`（`apiserver` 默认 `5234`） | 监听地址与端口（优先级：`--port` > `--conf` > 环境变量 > 模式默认），支持工作目录 `.env` 自动加载。 |
| `MCP_CONFIG_DIR` | 空 | YAML 配置目录路径（启用 `DiskStore`）。 |
| `MCP_WEB_DIR` | 空 | 前端构建产物目录（如 `unla/web/dist`），开启 SPA 静态托管与回退。 |
| `SUPER_ADMIN_USERNAME` / `SUPER_ADMIN_PASSWORD` | `admin` / `admin` | 初始超级管理员用户名与密码。 |
| `APISERVER_JWT_SECRET_KEY` | `Pls-Change-Me!` / `change-me-in-production-32-bytes!` | JWT HMAC-SHA256 签名密钥（**生产环境务必修改**）。 |
| `OAUTH2_ISSUER`（兼容 `MCP_OAUTH_ISSUER`） | `http://localhost:5235` | 内置 OAuth2 元数据 `issuer` 基地址。 |
| `INTERNAL_NETWORK_VALIDATION_ENABLED`（兼容 `MCP_ENABLE_ACL`） | `false`（YAML 缺省字段时默认 `true`） | 设为 `true` 时开启 SSRF 内网访问阻断与 DNS Pinning。 |
| `INTERNAL_NETWORK_ALLOWLIST` | 空（模板默认 `127.0.0.1/32,localhost,...`） | 允许访问的内网域名 / IP / CIDR 逗号分隔白名单。 |
| `SKIP_AUTO_MIGRATE` | `false` | 设为 `true`（等同 `--skip-migrate` 或 `database.auto_migrate: false`）时跳过启动期自动 DDL，供 K8s `initContainer` 或 DBA 预迁移后使用最小权限 DB 账号运行。 |

### 3.2 应用配置文件（`--conf`）

参考仓库内置模板 [configs/mcp-gateway.yaml](file:///Users/fangqq/Code/bl-mcp-gateway/configs/mcp-gateway.yaml) 与 [configs/apiserver.yaml](file:///Users/fangqq/Code/bl-mcp-gateway/configs/apiserver.yaml)，所有 YAML 值均支持 `${ENV_VAR}` 和 `${ENV_VAR:default}` 占位符展开。

```yaml
port: 5235
pid: "/tmp/bl-mcp-gateway.pid"
reload_switch: true
reload_interval: "600s"

logger:
  level: "info"            # trace / debug / info / warn / error
  format: "console"        # console / json (Zap 兼容行格式，自动携带 trace_id)
  output: "stdout"         # stdout / file
  file_path: "./logs/gateway.log"
  max_size: 100            # MB
  max_backups: 5
  max_age: 7               # 天
  compress: true
  time_zone: "UTC"         # UTC / Local / +08:00 / Asia/Shanghai 等
  time_format: ""          # Go 布局如 "2006-01-02 15:04:05"（留空为 RFC3339）

tracing:
  enabled: false
  service_name: "bl-mcp-gateway"
  endpoint: "localhost:4317"
  protocol: "grpc"         # grpc / http
  insecure: true           # 无 scheme 时自动补全 http:// 或 https://
  sampler_rate: 0.1
  headers: {}              # 透传到 OTLP HTTP headers / gRPC metadata（支持 YAML Map 或 k=v,k2=v2）
  capture:
    downstream_request:
      enabled: false
      body_enabled: false
      body_max_length: 4096
      max_field_length: 256
      include_fields: {}

forward:
  enabled: true
  header:
    allow_headers: "X-Trace-Id,X-Request-Id"   # 非空时独占生效（忽略 ignore_headers）
    ignore_headers: "Host,Content-Length,Connection"
    case_insensitive: true
    override_existing: false                   # 控制 mcp_arg 是否覆盖同名入站 Header
  mcp_arg:
    key_for_header: "__headers"                # 从工具参数中提取动态 Header

tool_access:
  internal_network:
    enabled: true                              # 开启 SSRF 防护 + DNS Pinning
    allowlist:
      - "10.0.0.0/24"
      - "internal.corp.local"

storage:
  type: "db"               # disk / db / api / memory
  revision_history_limit: 10
  disk:
    path: "./data/configs"
  database:
    type: "sqlite"         # sqlite / postgres / mysql
    dbname: "./data/unla.db"
    auto_migrate: true     # 生产配合 `migrate up` 或 DBA SQL 时可设为 false
    # host / port / user / password / sslmode（用于 postgres / mysql）

notifier:
  role: "both"             # sender / receiver / both
  type: "signal"           # signal / api / redis / composite
  signal:
    signal: "SIGHUP"
    pid: "/tmp/bl-mcp-gateway.pid"

session:
  type: "memory"           # memory / redis
  # redis:
  #   cluster_type: "single"           # single / cluster / sentinel（与 notifier.redis / auth.oauth2.storage.redis 共用统一格式）
  #   addr: "127.0.0.1:6379"           # cluster/sentinel 支持分号或逗号分隔多节点
  #   master_name: ""                  # sentinel 模式必填
  #   username: "default"
  #   password: ""
  #   sentinel_username: ""
  #   sentinel_password: ""
  #   db: 0                            # cluster 模式下自动忽略
  #   prefix: "session"
  #   topic: "mcp-gateway:session"
  #   ttl: "24h"

metrics:
  enabled: true
  path: "/metrics"
  namespace: "mcp_gateway"

# 以下字段在 --mode allinone / apiserver 下同时生效
i18n:
  path: "/etc/unla/i18n"   # 存在时自动加载 en.toml / zh.toml 覆盖内置中英文字典
super_admin:
  username: "${SUPER_ADMIN_USERNAME:admin}"
  password: "${SUPER_ADMIN_PASSWORD:admin}"
jwt:
  secret_key: "${APISERVER_JWT_SECRET_KEY:change-me-in-production-32-bytes!}"  # 建议 >= 32 字节（与 Go Unla HS256 Claims 1:1 互通）
  duration: "24h"
mcp:
  capabilities_refresh_interval: "120s"
  capabilities_cache_ttl: "5m"
```

---

## 4. MCP 业务 YAML 配置编写指南

### 4.1 REST API 转 MCP 完整示例

> 注意：默认租户 `default` 的租户前缀为 `/gateway`，因此 `tenant: default` 下的 `routers[].prefix` 必须以 `/gateway/` 开头（或精确等于 `/gateway`）。

```yaml
name: user-service
tenant: default

routers:
  - server: user-service
    prefix: /gateway/users
    ssePrefix: ""                 # 可选：反代场景下拼接到 SSE event: endpoint 前的前缀
    auth:
      mode: oauth2                # 可选：oauth2（内置 OAuth2） / jwt（调用期强制租户 JWT，发现与 tools/list 免鉴权） / none（跳过租户默认 JWT 放行）；缺省时租户配置了 jwtSecretKey 即自动在调用期开启 JWT 验签
    cors:
      allowOrigins: ["*"]
      allowMethods: ["GET", "POST", "DELETE", "OPTIONS"]
      allowHeaders: ["Content-Type", "Authorization", "Mcp-Session-Id"]
      exposeHeaders: ["Mcp-Session-Id"]
      allowCredentials: true

servers:
  - name: user-service
    description: "用户管理 MCP 服务"
    version: "1.0.0"
    instructions: "查询用户信息前请先确认邮箱格式。" # 可选：服务级使用说明，返回于 initialize / server/discover
    config:
      baseUrl: "http://127.0.0.1:5236"
      apiKey: '{{ env "USER_API_KEY" }}'
    allowedTools:                 # 仅暴露显式列入 allowedTools 的工具
      - get_user
      - update_avatar

tools:
  - name: get_user
    description: "按邮箱查询用户信息"
    method: GET
    endpoint: "{{ .Config.baseUrl }}/users/email/{{ .Args.email }}"
    headers:
      Authorization: "Bearer {{ .Config.apiKey }}"
      X-Caller: "{{ .Request.Headers.X-Caller }}"
      X-User-Id: "{{ .Request.Claims.user_id }}"      # 租户 JWT 验签后的可信 Claims（自动剥离客户端伪造同名头）
    args:
      - name: email
        position: path            # 支持: path / query / header / body / form-data
        required: true
        type: string
        description: "用户邮箱"
      - name: verbose
        position: query
        type: string
        default: "false"
    responseBody: |
      用户: {{ .Response.Data.username | upper }} ({{ .Response.Data.email }})
      主题: {{ safeGetOr "preferences.theme" .Response.Data "light" }}
    annotations:
      title: "查询用户"
      readOnlyHint: true
    meta:
      category: "user"

  - name: update_avatar
    description: "更新用户头像（Multipart Form-Data）"
    method: POST
    endpoint: "{{ .Config.baseUrl }}/users/{{ .Args.email }}/avatar"
    headers:
      Content-Type: "multipart/form-data"
    args:
      - name: email
        position: path
        required: true
        type: string
      - name: url
        position: form-data
        required: true
        type: string

prompts:
  - name: welcome_user
    description: "生成欢迎语"
    arguments:
      - name: username
        required: true
    promptResponse:
      - role: user
        content:
          type: text
          text: "请为新用户 {username} 写一段简短欢迎语。"
```

### 4.2 代理上游 MCP Server 示例（`stdio` / `sse` / `streamable-http`）

```yaml
name: proxy-bundle
tenant: default

routers:
  - server: local-stdio
    prefix: /gateway/local-stdio
  - server: remote-sse
    prefix: /gateway/remote-sse
  - server: remote-http
    prefix: /gateway/remote-http

mcpServers:
  - type: stdio
    name: local-stdio
    description: "本地知识检索 MCP"       # 可选：服务描述
    version: "1.0.0"                    # 可选：服务版本
    instructions: "仅返回可验证的文档结果。" # 可选：未配置时自动透传上游 initialize.instructions
    instructionsMode: replace           # 可选：replace（默认，覆盖上游） / append（追加到上游说明末尾）
    policy: onStart                     # onStart（常驻预热） / onDemand（按需拉起用完即毁）
    preinstalled: false
    command: "python3"
    args: ["/path/to/mcp_server.py"]
    config:                             # 可选：服务级公共变量（在 env / headers / url 中以 {{ .Config.key }} 引用）
      region: "cn-east"
    env:
      # 若 config 或 env 引用 .Request.*（含 .Request.Claims.*），网关会自动按请求隔离拉起临时子进程
      API_TOKEN: "{{ .Request.Headers.X-Api-Token }}"
      USER_ID: "{{ .Request.Claims.user_id }}"
      REGION: "{{ .Config.region }}"

  - type: sse
    name: remote-sse
    url: "http://upstream-host:8000/sse"
    headers:
      X-User-Id: "{{ .Request.Claims.user_id }}"
    proxy:                              # 可选：HTTP / HTTPS / SOCKS5 上游代理（仅 sse / streamable-http）
      type: http                        # http | https | socks5 | socks5h
      host: "proxy.corp.local"
      port: 8080

  - type: streamable-http
    name: remote-http
    description: "远程企业知识库"
    instructions: "查询前请先核对租户权限。"
    instructionsMode: append
    config:
      baseUrl: "http://upstream-host:8001"
      apiKey: '{{ env "KB_API_KEY" }}'
    url: "{{ .Config.baseUrl }}/mcp"
    headers:
      Authorization: "Bearer {{ .Config.apiKey }}"
      X-User-Id: "{{ .Request.Claims.user_id }}"
      X-Org-Id: "{{ .Request.Claims.org.id }}"
      X-Scopes: '{{ .Request.Claims.scopes | join "," }}'
    allowedTools:                       # 可选：省略=暴露全部上游工具；[]=禁用全部；[...]=仅允许白名单（同时拦截 tools/call）
      - search
    toolOverrides:                      # 可选：按上游工具名覆盖元数据（不改变工具名/请求体/响应裁剪）
      search:
        description: "检索企业知识库（只读）"
        inputSchema:
          type: object
          properties:
            query:
              type: string
              description: "检索关键词"
          required: ["query"]
        annotations:
          title: "知识检索"
          readOnlyHint: true
          destructiveHint: false
        meta:                           # 合并到 tools/list 与 tools/call 返回结果的 _meta（值为 null 可删除上游键）
          category: "knowledge"
```

---

## 5. 模板上下文与函数速查

### 5.1 模板根上下文变量

| 变量路径 | 含义 |
| --- | --- |
| `.Args.<name>` | 工具调用参数（已填充 `default` 默认值，JSON 字符串值自动规范化） |
| `.Config.<key>` | 当前 `server.config` 渲染后的配置项 |
| `.Request.Headers.<Name>` | 入站 HTTP 请求头（支持 Canonical Key 与大小写不敏感回退） |
| `.Request.Claims.<key>` | 租户数据面 JWT（`HS256`/`HS384`/`HS512`）验签通过后的可信 Payload Claims（支持嵌套对象与 Sprig 函数，如 `{{ .Request.Claims.org.id }}`） |
| `.Request.Query.<key>` / `.Request.Cookies.<key>` | 入站查询参数与 Cookie |
| `.Response.Data` | 上游 JSON 响应解析结果（数组字段兼容 `fromJSON` 及直接索引） |
| `.Response.Body` | 上游原始响应文本 |

### 5.2 支持的模板语法与内置函数（95 组）

- **控制流与语法**：`{{- ... -}}`、`{{ if ... }}...{{ else if ... }}...{{ else }}...{{ end }}`、`{{ range $i, $v := ... }}...{{ else }}...{{ end }}`、`{{ with ... }}...{{ end }}`、`{{ define "t" }}...{{ end }}`、`{{ template "t" . }}`、`{{ block "t" . }}...{{ end }}`、管道 `a \| b`、变量 `$x := ...` / `$x = ...`、根变量 `$`、括号链式字段访问 `(index .Response.Data.items 0).title`。
- **Unla 核心函数**：`env`、`fromJSON`/`fromJson`、`mustFromJson`、`toJSON`/`toJson`、`toPrettyJson`、`safeGet`、`safeGetOr`。
- **默认值与流程**：`default`、`empty`、`coalesce`、`ternary`。
- **字符串与格式化**：`print`、`println`、`printf`、`quote`、`squote`、`toString`、`int`/`int64`/`atoi`、`float64`、`trim`、`trimAll`、`trimPrefix`、`trimSuffix`、`upper`、`lower`、`title`、`untitle`、`cat`、`substr`、`trunc`、`repeat`、`nospace`、`indent`、`nindent`、`replace`、`contains`、`hasPrefix`、`hasSuffix`、`split`、`splitList`、`join`。
- **列表与字典**：`list`/`tuple`、`append`、`prepend`、`first`、`last`、`rest`、`initial`、`reverse`、`uniq`、`compact`、`has`、`slice`、`len`、`index`、`dict`、`get`、`set`、`unset`、`hasKey`、`keys`、`values`、`merge`。
- **正则与编码/时间/数学/比较**：`regexMatch`、`regexFind`、`regexFindAll`、`regexReplaceAll`、`regexReplaceAllLiteral`、`regexSplit`、`b64enc`、`b64dec`、`urlquery`、`uuidv4`、`now`、`unixEpoch`、`date`、`eq`/`ne`/`lt`/`le`/`gt`/`ge`、`and`/`or`/`not`、`add`/`add1`/`sub`/`mul`/`div`/`mod`/`max`/`min`、`typeOf`/`kindOf`/`kindIs`/`typeIs`。

---

## 6. MCP 客户端接入示例

### 6.1 Stateful Streamable HTTP（`2024-11-05`）

```bash
# 1. 初始化会话（返回 text/event-stream 与响应头 Mcp-Session-Id）
curl -i -X POST http://127.0.0.1:5235/gateway/users/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}'

# 2. 发送 initialized 通知（返回 202）
curl -X POST http://127.0.0.1:5235/gateway/users/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SID" \
  -d '{"jsonrpc":"2.0","method":"notifications/initialized"}'

# 3. 列出工具 / 调用工具
curl -X POST http://127.0.0.1:5235/gateway/users/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H "Mcp-Session-Id: $SID" \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"get_user","arguments":{"email":"a@b.com"}}}'

# 4. 销毁会话（返回 200 OK）
curl -X DELETE http://127.0.0.1:5235/gateway/users/mcp -H "Mcp-Session-Id: $SID"
```

### 6.2 Modern Stateless Streamable HTTP（`2026-07-28`）

无需建连与会话状态，直接返回 `application/json`：

```bash
# 1. 服务发现
curl -X POST http://127.0.0.1:5235/gateway/users/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: server/discover' \
  -d '{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}}'

# 2. 直接调用工具（需携带与 params.name 一致的 Mcp-Name，非 ASCII 名称可用 =?base64?<b64>?=）
curl -X POST http://127.0.0.1:5235/gateway/users/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -H 'MCP-Protocol-Version: 2026-07-28' \
  -H 'Mcp-Method: tools/call' \
  -H 'Mcp-Name: get_user' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"},"name":"get_user","arguments":{"email":"a@b.com"}}}'
```

### 6.3 Legacy SSE（`/sse` + `/message`）

```bash
# 终端 1：建立 SSE 长连接，首帧将收到 event: endpoint 和 data: /gateway/users/message?sessionId=<SID>
curl -N http://127.0.0.1:5235/gateway/users/sse

# 终端 2：投递 JSON-RPC 消息（返回 202 Accepted，结果推送到终端 1）
curl -X POST "http://127.0.0.1:5235/gateway/users/message?sessionId=$SID" \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'

# 断线重放：重连时携带 Mcp-Session-Id 与 Last-Event-ID 即可补发遗漏事件
curl -N -H "Mcp-Session-Id: $SID" -H "Last-Event-ID: 1" http://127.0.0.1:5235/gateway/users/sse
```

### 6.4 OAuth2 受保护路由接入

当路由设置 `auth.mode: oauth2` 时，可依次调用内置端点获取 Bearer Token：
1. `GET /.well-known/oauth-authorization-server` 获取端点元数据。
2. `POST /register` 注册客户端（必填非空 `redirect_uris`）获取 `client_id` / `client_secret`。
3. 走 `GET/POST /authorize`（PKCE `S256`）获取 `code`，再调 `POST /token`（`grant_type=authorization_code` 或 `client_credentials` 或 `refresh_token`）换取 `access_token`。
4. 访问 MCP 端点时携带 `Authorization: Bearer <access_token>`；撤销令牌调用 `POST /revoke`。

---

## 7. 控制面 REST API 速查表

所有受保护接口需携带 `Authorization: Bearer <JWT>`，支持 `Accept-Language: zh-CN` / `en-US` 切换错误与提示语言。

| 分组 | 方法与路径 | 权限 | 说明 |
| --- | --- | --- | --- |
| **公开** | `GET /api/runtime-config` | 公开 | 前端运行时配置 |
| | `POST /api/auth/login` | 公开 | 账号密码登录获取 JWT |
| | `GET /api/auth/oauth/providers` | 公开 | 外部 OAuth 提供商（固定 `{ "providers": {} }`） |
| **用户** | `POST /api/auth/change-password` | 登录用户 | 修改当前用户密码 |
| | `GET /api/auth/user` / `GET /api/auth/user/info` | 登录用户 | 获取当前用户信息及所属租户 |
| | `GET /api/auth/users` | Admin | 用户列表（返回裸 JSON 数组） |
| | `POST /api/auth/users` / `PUT /api/auth/users` | Admin | 创建 / 更新用户（含启停 `isActive`） |
| | `PUT /api/auth/users/tenants` | Admin | 更新用户关联租户 |
| | `GET /api/auth/users/{username}` | 本人或 Admin | 查询单用户详情与租户列表 |
| | `DELETE /api/auth/users/{username}` | Admin | 删除用户 |
| **租户** | `GET /api/auth/tenants` / `GET /api/auth/tenants/{name}` | 登录用户（按权限） | 查询租户列表/详情 |
| | `POST /api/auth/tenants` / `PUT /api/auth/tenants` / `DELETE /api/auth/tenants/{name}` | Admin | 创建 / 更新 / 删除租户 |
| **MCP 配置** | `GET /api/mcp/configs` | 登录用户（按租户） | 列表（支持 `?tenant=`、`?tenantId=`、`?includeDeleted=true`） |
| | `POST /api/mcp/configs` / `PUT /api/mcp/configs` | 登录用户（按租户） | 创建 / 更新配置（支持 `application/yaml` 或 `application/json`） |
| | `DELETE /api/mcp/configs/{tenant}/{name}` | 登录用户（按租户） | 软删除配置（写入 `Delete` 版本并下线路由） |
| | `GET /api/mcp/configs/names` | 登录用户 | 获取配置名称列表 |
| | `GET /api/mcp/configs/versions` | 登录用户 | 查询版本历史（支持 `?tenant=`、`?names=a,b`，按 `version DESC`） |
| | `POST /api/mcp/configs/{tenant}/{name}/versions/{version}/active` | 登录用户（按租户） | 回滚/激活指定历史版本（可恢复已软删配置） |
| | `POST /api/mcp/configs/sync` | Admin | 全量重新加载配置并通知数据面热同步 |
| | `GET /api/mcp/capabilities/{tenant}/{name}` | 登录用户（按租户） | 查询实时/缓存的工具、提示词、使用说明与服务元信息 |
| | `POST /api/mcp/servers/probe` | 登录用户（按租户） | 实时探测上游代理 MCP 服务（`stdio` / `sse` / `streamable-http`）返回原始工具列表与上游 `instructions`（供控制台勾选白名单与配置覆盖） |
| **OpenAPI** | `POST /api/openapi/import` | 登录用户（按租户） | 上传 OpenAPI 3.x / Swagger 2.0（`multipart/form-data`：`file`、`tenantName`、`prefix`；或原始 body + query 参数）并立即生效 |
| **Chat** | `GET /api/chat/sessions` / `DELETE /api/chat/sessions/{id}` | 登录用户 | 会话列表与删除 |
| | `PUT /api/chat/sessions/{id}/title` | 登录用户 | 修改会话标题 |
| | `GET /api/chat/sessions/{id}/messages?page=1&pageSize=20` | 登录用户 | 分页获取会话消息 |
| | `POST /api/chat/messages` | 登录用户 | 追加消息（自动建会话） |
| | `GET /api/chat/systemprompt` / `PUT /api/chat/systemprompt` | 登录用户 | 读写系统提示词 |

---

## 8. 容器化与 Kubernetes 部署

仓库已内置开箱即用的部署清单：

- **后端镜像构建**：[deploy/docker/Dockerfile](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/docker/Dockerfile)（Rust 1.90 多阶段 + BuildKit 缓存 + `debian:12-slim`）
- **前端镜像构建**：[deploy/docker/Dockerfile.web](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/docker/Dockerfile.web)（Node 22 + pnpm 9.15 构建 `web/` -> Nginx 托管 SPA + [nginx.conf](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/docker/nginx.conf) 反代 `/api/*`、`/ws/*`）
- **Docker Compose（前后端分离，自带 PostgreSQL + Redis + 前置 `migrate`）**：[deploy/docker/docker-compose.yaml](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/docker/docker-compose.yaml)
  ```bash
  cp deploy/docker/.env.example deploy/docker/.env
  # 按需修改 deploy/docker/.env 中的端口、密码、PUBLIC_GATEWAY_URL 与国内镜像加速参数
  docker compose -f deploy/docker/docker-compose.yaml --env-file deploy/docker/.env up -d --build
  ```
- **Docker Compose（复用现有外部 `db` + `redis` 网络）**：[deploy/docker/docker-compose.external-infra.yaml](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/docker/docker-compose.external-infra.yaml)
  ```bash
  docker compose -f deploy/docker/docker-compose.external-infra.yaml --env-file deploy/docker/.env up -d --build
  ```
- **Kubernetes Deployment + Service**（已内置 `initContainers` 执行 `bl-mcp-gateway migrate up`，主容器启用 `--skip-migrate` 及 `/healthz` `/ready` 探针）：[deploy/k8s/deployment.yaml](file:///Users/fangqq/Code/bl-mcp-gateway/deploy/k8s/deployment.yaml)
  ```bash
  kubectl apply -f deploy/k8s/deployment.yaml
  ```

### 8.1 上线前数据库迁移（Migration）流程

`bl-mcp-gateway` 内置跨方言版本化迁移引擎（记录在 `schema_migrations` 表，支持 SQLite / PostgreSQL / Oracle MySQL 5.7/8.0/8.4+），推荐按环境选择以下三种上线方式之一：

1. **CLI 预迁移（推荐：CI/CD 发布流水线或 K8s `initContainer`）**：
   ```bash
   # 1. 上线前只读检查待执行版本（不修改库）
   bl-mcp-gateway migrate status --conf ./configs/mcp-gateway.yaml

   # 2. 执行版本化迁移（PostgreSQL/MySQL 自动加会话级分布式锁防多副本并发冲突）
   bl-mcp-gateway migrate up --conf ./configs/mcp-gateway.yaml

   # 3. 启动业务进程时关闭启动期 DDL（可用无 DDL 权限的最小权限 DB 账号）
   bl-mcp-gateway --mode allinone --conf ./configs/mcp-gateway.yaml --skip-migrate
   ```
2. **DBA 人工审核 SQL 脚本**：
   - 全新安装：[configs/db/mysql/base.sql](file:///Users/fangqq/Code/bl-mcp-gateway/configs/db/mysql/base.sql) / [configs/db/postgres/base.sql](file:///Users/fangqq/Code/bl-mcp-gateway/configs/db/postgres/base.sql)
   - 从存量 Go Unla 增量升级：[configs/db/mysql/upgrade_from_unla.sql](file:///Users/fangqq/Code/bl-mcp-gateway/configs/db/mysql/upgrade_from_unla.sql) / [configs/db/postgres/upgrade_from_unla.sql](file:///Users/fangqq/Code/bl-mcp-gateway/configs/db/postgres/upgrade_from_unla.sql)
   - 脚本执行后已预写 `schema_migrations`，主程序配置 `database.auto_migrate: false`（或 `SKIP_AUTO_MIGRATE=true`）即可跳过全部 DDL。
3. **开发/单机零配置自动迁移（默认行为）**：
   - 未关闭 `auto_migrate` 时，启动期会自动执行快路径版本检查，仅在存在待执行迁移时加锁补齐表/列，无需人工干预。

---

## 9. 常见问题与排查

1. **创建配置返回 `400 Router prefix must start with tenant prefix...`**
   - 默认租户 `default` 的前缀是 `/gateway`，请确保 `routers[].prefix` 为 `/gateway/<name>` 或 `/gateway`；若使用自定义租户（如 `team-a` 前缀 `/team-a`），则需匹配 `/team-a` 或 `/team-a/...`。
2. **工具在 YAML 中定义了，但 `tools/list` 看不到**
   - 网关严格对齐 Unla 规则：仅暴露显式列在 `servers[].allowedTools` 中的工具名称。
3. **调用 `POST /:prefix/mcp` 返回 `406 Not Acceptable`**
   - Streamable HTTP 协议要求 `Accept` 请求头同时包含 `application/json` 和 `text/event-stream`（或 `*/*`）。
4. **本地测试调用 `127.0.0.1` 下游报 ACL 拒绝**
   - 检查是否开启了 `INTERNAL_NETWORK_VALIDATION_ENABLED=true`（或 `tool_access.internal_network.enabled` 在 `--conf` 中被省略导致默认 fail-closed `true`）；本地测试请显式设为 `false`，或在 `allowlist` 中放行目标 IP/域名/CIDR。
5. **修改磁盘 YAML 后路由未生效**
   - 手动修改磁盘文件后，执行 `bl-mcp-gateway reload --pid <pidfile>`（发送 `SIGHUP`），或调用 `POST /api/mcp/configs/sync` / `POST /_reload` 触发即时重载。
6. **从存量 Go Unla 数据库平滑迁移**
   - `bl-mcp-gateway` 使用 **SeaORM 1.1** 与 Unla 的 8 张核心表完全 1:1 对齐，并内置版本化迁移引擎（`20250101_0001_initial_unla_schema`、`20250601_0002_prompts_and_chat_reasoning`、`20261207_0003_tenant_jwt_secret_key`）。上线前可执行 `bl-mcp-gateway migrate status/up --conf <yaml>` 或提交 `configs/db/{mysql,postgres}/upgrade_from_unla.sql` 给 DBA 审核，无损补齐 `prompts`、`reasoning_content`、`tenants.jwt_secret_key`、`chat_settings` 与 `schema_migrations`。
