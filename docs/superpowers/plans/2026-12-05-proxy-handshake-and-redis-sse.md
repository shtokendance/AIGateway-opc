# MCP Proxy 自动握手、Header 透传与跨实例 Redis SSE 路由 实施计划

> **针对智能体工作者：** 必需子技能：使用 `subagent-driven-development`（推荐）或 `executing-plans` 按任务实施此计划。步骤使用复选框 (`- [ ]`) 语法进行追踪。注意：当前工作区 `/Users/fangqq/Code/bl-mcp-gateway` 处于离线 Cargo 环境，所有构建与测试命令必须加 `--offline`（且不新增未缓存的 crate）。

**目标：** 补齐 `bl-mcp-gateway` 对比 `Unla` 的最后两项核心数据面差距：（1）上游 `stdio`/`sse`/`streamable-http` MCP Proxy 自动 `initialize` + `notifications/initialized` 握手、`onDemand` 进程回收与下游 Header 透传；（2）多副本集群部署下的 Redis Pub/Sub 跨实例 SSE 实时事件路由与删除广播。

**架构：**
1. 在 `mcp-core` 的 `StdioPool` 与 `HttpExecutor` 中，分别为 `stdio`、`streamable-http`、`sse` 上游连接补齐首次连接自动 MCP 握手（缓存 `InitializeResult` 避免重复握手报错）、严格 JSON-RPC `id` 匹配、`onDemand` 生命周期释放，以及受 `ForwardConfig` 控制的下游请求头透传（剥离 hop-by-hop 与会话专用头）。
2. 在 `mcp-core` 的 `SessionStore` 中抽象可插拔 `ClusterSessionBackend` trait，提供生产级 `RedisClusterBackend`（复用 `redis 0.27` `get_async_pubsub()` + `SETEX`/`SADD`/`EXPIRE` 续期，对齐 `unla/internal/mcp/session/redis.go`）与测试级 `InProcessClusterBackend`，实现“Node A 建 SSE 长连接 + Node B 处理 `POST /message` 并实时推送到 Node A SSE 流”的无粘性跨节点路由。

**技术栈：** Rust 2024、`axum 0.8`、`tokio 1.53`、`reqwest 0.13`、`redis 0.27.6`、`serde_json`、`futures-util`

---

## 文件结构规划

| 文件 | 变更类型 | 职责 |
|---|---|---|
| `crates/mcp-core/src/stdio.rs` | 修改 | 严格 `id` 匹配、自动 `initialize` + `notifications/initialized` 握手、缓存 `init_result`、`onDemand` 退出回收 |
| `crates/mcp-core/src/executor.rs` | 修改 | 上游 `streamable-http` / `sse` 自动握手与会话状态、`build_proxy_forward_headers` 透传、新增 `*_with_request` 接口 |
| `crates/mcp-core/src/router.rs` | 修改 | 代理分支透传 `Some(&req_wrap)` 至 `proxy_mcp_sse_with_request` / `proxy_mcp_streamable_with_request` |
| `crates/mcp-core/src/session.rs` | 修改 | `ClusterSessionBackend` trait、`InProcessClusterBackend`、`RedisClusterBackend`（Pub/Sub 订阅与断线重连）、跨节点事件与关闭分发 |
| `crates/mcp-gateway-bin/src/lib.rs` | 修改 | 将 `c.session.redis.topic` 接入 `SessionStore::with_redis_topic` |
| `crates/mcp-core/tests/phase3_stdio_oauth.rs` | 修改 | 新增 STDIO 严格握手 + `env` 模板测试、Streamable/SSE Proxy 握手 + Header 透传测试 |
| `crates/mcp-core/tests/gateway_suite.rs` | 修改 | 新增双网关实例（Node A + Node B）跨节点 SSE 路由与 `DELETE /mcp` 断开传播测试 |

---

### 任务 1：STDIO MCP Proxy 自动握手、严格 ID 匹配与 `onDemand` 生命周期

**文件：**
- 修改：`crates/mcp-core/src/stdio.rs:1-190`
- 测试：`crates/mcp-core/tests/phase3_stdio_oauth.rs`

- [x] **步骤 1：编写失败的测试（严格要求先 `initialize` + `notifications/initialized` 才允许 `tools/list` 的 STDIO 服务 + 请求头模板 `env`）**

在 `crates/mcp-core/tests/phase3_stdio_oauth.rs` 末尾追加：

```rust
#[tokio::test]
async fn stdio_proxy_auto_initializes_strict_mcp_server_and_renders_request_env() {
    // Strict STDIO MCP server: rejects tools/list unless `initialize` AND `notifications/initialized` arrived first.
    let strict_py = r#"import os, sys, json
initialized = False
got_notif = False
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    method = req.get("method")
    rid = req.get("id")
    if method == "initialize":
        initialized = True
        print(json.dumps({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"strict-py","version":"1.0"},"capabilities":{}}}), flush=True)
    elif method == "notifications/initialized":
        got_notif = True
    elif method == "tools/list":
        if not (initialized and got_notif):
            print(json.dumps({"jsonrpc":"2.0","id":rid,"error":{"code":-32002,"message":"not initialized"}}), flush=True)
        else:
            print(json.dumps({"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"echo","token":os.environ.get("API_TOKEN","")}]}}), flush=True)
"#;

    let mut env = BTreeMap::new();
    env.insert("API_TOKEN".into(), "{{.Request.Headers.X-Api-Key}}".into());

    let cfg = MCPConfig {
        name: "strict-stdio".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "strict-py".into(),
            prefix: "/gateway/strict-py".into(),
            sse_prefix: None,
            cors: None,
            auth: None,
        }],
        mcp_servers: vec![MCPServerConfig {
            server_type: "stdio".into(),
            name: "strict-py".into(),
            command: Some("python3".into()),
            args: vec!["-c".into(), strict_py.into()],
            env,
            url: None,
            policy: "onDemand".into(),
            preinstalled: false,
        }],
        ..Default::default()
    };

    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
    let app = gateway_router(GatewayAppState::new(hot, exec));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();
    // Call tools/list directly without downstream initialize -> gateway must auto-handshake upstream first!
    let resp: Value = client
        .post(format!("http://{addr}/gateway/strict-py/mcp"))
        .header("X-Api-Key", "tok-secret-42")
        .json(&json!({"jsonrpc":"2.0","id":7,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp["error"].is_null(), "unexpected error: {resp}");
    assert_eq!(resp["result"]["tools"][0]["name"], "echo");
    assert_eq!(resp["result"]["tools"][0]["token"], "tok-secret-42");
}
```

- [x] **步骤 2：运行测试并验证其失败**

运行：`cargo test -p mcp-core --test phase3_stdio_oauth stdio_proxy_auto_initializes --offline`
预期：失败（`strict-py` 返回 `not initialized` 错误，因为网关尚未自动发送 `initialize` + `notifications/initialized`）。

- [x] **步骤 3：实现 `crates/mcp-core/src/stdio.rs` 自动握手、严格 ID 匹配与 `onDemand` 回收**

更新 `crates/mcp-core/src/stdio.rs`：

```rust
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use mcp_config::mcp::{MCPConfig, MCPServerConfig};
use mcp_template::context::RequestWrapper;
use mcp_template::{TemplateContext, render_template};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, RwLock};

use crate::error::CoreError;
use crate::protocol::{JsonRpcRequest, JsonRpcResponse, PROTOCOL_VERSION};

struct StdioProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    init_result: Option<Value>,
}

/// Manages pooled STDIO MCP child processes (`onDemand` / `onStart` / `preinstalled`)
/// with automatic MCP `initialize` + `notifications/initialized` handshake and
/// request-scoped template env expansion.
#[derive(Clone, Default)]
pub struct StdioPool {
    procs: Arc<RwLock<HashMap<String, Arc<Mutex<StdioProcess>>>>>,
}

impl StdioPool {
    pub fn new() -> Self {
        Self::default()
    }

    fn key_for(cfg: &MCPServerConfig) -> String {
        format!("{}:{}", cfg.name, cfg.command.as_deref().unwrap_or(""))
    }

    fn is_ephemeral(cfg: &MCPServerConfig) -> bool {
        cfg.policy.eq_ignore_ascii_case("onDemand")
            || cfg.env.values().any(|v| v.contains(".Request"))
    }

    /// Pre-spawns STDIO servers configured with `policy: onStart`, and verifies
    /// `preinstalled: true` servers by spawning, initializing, and cleanly stopping them.
    pub async fn prestart(&self, configs: &[MCPConfig]) {
        for cfg in configs {
            if cfg.deleted_at.is_some() {
                continue;
            }
            for ms in &cfg.mcp_servers {
                if ms.server_type != "stdio" {
                    continue;
                }
                if ms.policy.eq_ignore_ascii_case("onStart") {
                    let key = Self::key_for(ms);
                    if self.procs.read().await.contains_key(&key) {
                        continue;
                    }
                    match spawn_and_init_stdio(ms, None).await {
                        Ok(proc) => {
                            self.procs
                                .write()
                                .await
                                .entry(key)
                                .or_insert_with(|| Arc::new(Mutex::new(proc)));
                        }
                        Err(e) => {
                            tracing::warn!(server = %ms.name, error = %e, "failed to prestart stdio server");
                        }
                    }
                } else if ms.preinstalled {
                    match spawn_and_init_stdio(ms, None).await {
                        Ok(mut proc) => {
                            let _ = proc.child.kill().await;
                        }
                        Err(e) => {
                            tracing::warn!(server = %ms.name, error = %e, "preinstalled stdio check failed");
                        }
                    }
                }
            }
        }
    }

    pub async fn shutdown_all(&self) {
        let procs: Vec<_> = self.procs.write().await.drain().map(|(_, v)| v).collect();
        for p in procs {
            let mut guard = p.lock().await;
            let _ = guard.child.kill().await;
        }
    }

    pub async fn call(&self, cfg: &MCPServerConfig, rpc: &JsonRpcRequest) -> Result<JsonRpcResponse, CoreError> {
        self.call_with_request(cfg, rpc, None).await
    }

    pub async fn call_with_request(
        &self,
        cfg: &MCPServerConfig,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
    ) -> Result<JsonRpcResponse, CoreError> {
        if Self::is_ephemeral(cfg) {
            let mut proc = spawn_and_init_stdio(cfg, incoming_req).await?;
            let res = if rpc.method == "initialize" {
                if let Some(cached) = proc.init_result.clone() {
                    Ok(JsonRpcResponse::ok(rpc.id.clone(), cached))
                } else {
                    send_and_read(&mut proc, rpc).await
                }
            } else {
                send_and_read(&mut proc, rpc).await
            };
            let _ = proc.child.kill().await;
            return res;
        }

        let key = Self::key_for(cfg);
        let proc_lock = {
            let guard = self.procs.read().await;
            guard.get(&key).cloned()
        };

        let proc_lock = match proc_lock {
            Some(p) => p,
            None => {
                let spawned = Arc::new(Mutex::new(spawn_and_init_stdio(cfg, incoming_req).await?));
                let mut guard = self.procs.write().await;
                guard.entry(key.clone()).or_insert(spawned).clone()
            }
        };

        let mut proc = proc_lock.lock().await;
        if rpc.method == "initialize"
            && let Some(cached) = proc.init_result.clone()
        {
            return Ok(JsonRpcResponse::ok(rpc.id.clone(), cached));
        }
        match send_and_read(&mut proc, rpc).await {
            Ok(resp) => Ok(resp),
            Err(e) => {
                self.procs.write().await.remove(&key);
                let _ = proc.child.kill().await;
                Err(e)
            }
        }
    }
}

async fn write_json_line<T: serde::Serialize>(proc: &mut StdioProcess, payload: &T) -> Result<(), CoreError> {
    let mut line =
        serde_json::to_string(payload).map_err(|e| CoreError::Internal(format!("serialize stdio rpc: {e}")))?;
    line.push('\n');
    proc.stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| CoreError::Upstream(format!("stdio write failed: {e}")))?;
    proc.stdin
        .flush()
        .await
        .map_err(|e| CoreError::Upstream(format!("stdio flush failed: {e}")))?;
    Ok(())
}

async fn send_and_read(proc: &mut StdioProcess, rpc: &JsonRpcRequest) -> Result<JsonRpcResponse, CoreError> {
    write_json_line(proc, rpc).await?;

    // Skip stray non-JSON stdout lines or notifications until the matching JSON-RPC response arrives.
    for _ in 0..64 {
        let mut resp_line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(60), proc.stdout.read_line(&mut resp_line))
            .await
            .map_err(|_| CoreError::Upstream("stdio response timed out".into()))?
            .map_err(|e| CoreError::Upstream(format!("stdio read failed: {e}")))?;
        if n == 0 {
            return Err(CoreError::Upstream("stdio child process closed stdout".into()));
        }
        let trimmed = resp_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_str::<JsonRpcResponse>(trimmed) {
            let id_matches = match &rpc.id {
                Some(_) => parsed.id == rpc.id,
                None => true,
            };
            if id_matches {
                return Ok(parsed);
            }
        }
    }

    Err(CoreError::Upstream(
        "no matching json-rpc response received from stdio child".into(),
    ))
}

async fn spawn_and_init_stdio(
    cfg: &MCPServerConfig,
    incoming_req: Option<&RequestWrapper>,
) -> Result<StdioProcess, CoreError> {
    let mut proc = spawn_stdio(cfg, incoming_req)?;
    let init_req = JsonRpcRequest {
        jsonrpc: "2.0".into(),
        id: Some(json!("__gateway_init__")),
        method: "initialize".into(),
        params: Some(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": "mcp-gateway",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
    };
    match send_and_read(&mut proc, &init_req).await {
        Ok(resp) => {
            if let Some(err) = resp.error {
                let _ = proc.child.kill().await;
                return Err(CoreError::Upstream(format!(
                    "stdio initialize failed: {} ({})",
                    err.message, err.code
                )));
            }
            proc.init_result = resp.result;
            let notif = JsonRpcRequest {
                jsonrpc: "2.0".into(),
                id: None,
                method: "notifications/initialized".into(),
                params: None,
            };
            let _ = write_json_line(&mut proc, &notif).await;
            Ok(proc)
        }
        Err(e) => {
            let _ = proc.child.kill().await;
            Err(e)
        }
    }
}

fn spawn_stdio(cfg: &MCPServerConfig, incoming_req: Option<&RequestWrapper>) -> Result<StdioProcess, CoreError> {
    let cmd_name = cfg
        .command
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::BadRequest(format!("stdio server '{}' missing command", cfg.name)))?;

    let mut cmd = Command::new(cmd_name);
    cmd.args(&cfg.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut ctx = TemplateContext::new();
    if let Some(req) = incoming_req {
        ctx.request = req.clone();
    }
    for (k, v) in &cfg.env {
        let rendered = render_template(v, &ctx)?;
        cmd.env(k, rendered);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Upstream(format!("failed spawning stdio '{cmd_name}': {e}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| CoreError::Internal("missing child stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::Internal("missing child stdout".into()))?;

    Ok(StdioProcess {
        child,
        stdin,
        stdout: BufReader::new(stdout),
        init_result: None,
    })
}
```

- [x] **步骤 4：运行测试并验证通过**

运行：`cargo test -p mcp-core --test phase3_stdio_oauth --offline`
预期：`stdio_proxy_and_oauth2_preauth_flow` 与 `stdio_proxy_auto_initializes_strict_mcp_server_and_renders_request_env` 均通过（2 passed; 0 failed）。

---

### 任务 2：Upstream SSE & Streamable-HTTP MCP Proxy 自动握手与下游 Header 透传

**文件：**
- 修改：`crates/mcp-core/src/executor.rs:21-65, 340-570`
- 修改：`crates/mcp-core/src/router.rs:380-405`
- 测试：`crates/mcp-core/tests/phase3_stdio_oauth.rs`

- [x] **步骤 1：编写失败的测试（严格上游 Streamable HTTP + 严格上游 SSE MCP 服务 + Header 透传）**

在 `crates/mcp-core/tests/phase3_stdio_oauth.rs` 末尾追加：

```rust
#[tokio::test]
async fn http_and_sse_mcp_proxy_auto_handshake_and_header_forwarding() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::response::sse::{Event, Sse};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use futures_util::stream;
    use mcp_config::app::{ForwardConfig, ForwardHeaderConfig};
    use tokio::sync::mpsc;

    // 1. Strict Streamable HTTP upstream MCP server
    let streamable_inited = Arc::new(AtomicBool::new(false));
    let streamable_notif = Arc::new(AtomicBool::new(false));
    let s_init = streamable_inited.clone();
    let s_notif = streamable_notif.clone();
    let streamable_app = Router::new().route(
        "/mcp",
        post(move |headers: HeaderMap, Json(rpc): Json<Value>| {
            let s_init = s_init.clone();
            let s_notif = s_notif.clone();
            async move {
                let method = rpc["method"].as_str().unwrap_or("");
                let rid = rpc.get("id").cloned();
                let fwd_tok = headers
                    .get("x-tenant-token")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let mut resp = match method {
                    "initialize" => {
                        s_init.store(true, Ordering::SeqCst);
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": rid,
                            "result": { "protocolVersion": "2025-03-26", "serverInfo": { "name": "up-streamable", "version": "1.0" }, "capabilities": {} }
                        }))
                        .into_response()
                    }
                    "notifications/initialized" => {
                        s_notif.store(true, Ordering::SeqCst);
                        StatusCode::ACCEPTED.into_response()
                    }
                    "tools/list" => {
                        if !s_init.load(Ordering::SeqCst) || !s_notif.load(Ordering::SeqCst) {
                            Json(json!({"jsonrpc":"2.0","id":rid,"error":{"code":-32002,"message":"not initialized"}})).into_response()
                        } else {
                            Json(json!({"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"remote_http_tool","fwd":fwd_tok}]}})).into_response()
                        }
                    }
                    _ => Json(json!({"jsonrpc":"2.0","id":rid,"result":{}})).into_response(),
                };
                resp.headers_mut()
                    .insert("mcp-session-id", "upstream-sid-99".parse().unwrap());
                resp
            }
        }),
    );
    let st_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let st_addr = st_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(st_listener, streamable_app).await;
    });

    // 2. Strict Legacy SSE upstream MCP server
    let sse_inited = Arc::new(AtomicBool::new(false));
    let sse_notif = Arc::new(AtomicBool::new(false));
    let (sse_tx, sse_rx) = mpsc::channel::<String>(16);
    let sse_rx_slot = Arc::new(tokio::sync::Mutex::new(Some(sse_rx)));
    let sse_tx_post = sse_tx.clone();
    let si = sse_inited.clone();
    let sn = sse_notif.clone();
    let sse_app = Router::new()
        .route(
            "/sse",
            get(move || {
                let rx_slot = sse_rx_slot.clone();
                async move {
                    let rx = rx_slot.lock().await.take().unwrap();
                    let first = stream::once(async {
                        Ok::<Event, std::convert::Infallible>(Event::default().event("endpoint").data("/message"))
                    });
                    let tail = stream::unfold(rx, |mut rx| async move {
                        let data = rx.recv().await?;
                        Some((
                            Ok::<Event, std::convert::Infallible>(Event::default().event("message").data(data)),
                            rx,
                        ))
                    });
                    use futures_util::StreamExt;
                    Sse::new(first.chain(tail))
                }
            }),
        )
        .route(
            "/message",
            post(move |headers: HeaderMap, Json(rpc): Json<Value>| {
                let tx = sse_tx_post.clone();
                let si = si.clone();
                let sn = sn.clone();
                async move {
                    let method = rpc["method"].as_str().unwrap_or("");
                    let rid = rpc.get("id").cloned();
                    let fwd_tok = headers
                        .get("x-tenant-token")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    match method {
                        "initialize" => {
                            si.store(true, Ordering::SeqCst);
                            let _ = tx
                                .send(
                                    json!({"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2025-03-26","capabilities":{}}})
                                        .to_string(),
                                )
                                .await;
                        }
                        "notifications/initialized" => {
                            sn.store(true, Ordering::SeqCst);
                        }
                        "tools/list" => {
                            let msg = if !si.load(Ordering::SeqCst) || !sn.load(Ordering::SeqCst) {
                                json!({"jsonrpc":"2.0","id":rid,"error":{"code":-32002,"message":"not initialized"}})
                            } else {
                                json!({"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"remote_sse_tool","fwd":fwd_tok}]}})
                            };
                            let _ = tx.send(msg.to_string()).await;
                        }
                        _ => {}
                    }
                    StatusCode::ACCEPTED
                }
            }),
        );
    let sse_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sse_addr = sse_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(sse_listener, sse_app).await;
    });

    // 3. Configure gateway with ForwardConfig enabled for X-Tenant-Token
    let cfg = MCPConfig {
        name: "proxy-http-sse".into(),
        tenant: "default".into(),
        routers: vec![
            RouterConfig {
                server: "up-st".into(),
                prefix: "/gateway/up-st".into(),
                sse_prefix: None,
                cors: None,
                auth: None,
            },
            RouterConfig {
                server: "up-sse".into(),
                prefix: "/gateway/up-sse".into(),
                sse_prefix: None,
                cors: None,
                auth: None,
            },
        ],
        mcp_servers: vec![
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "up-st".into(),
                url: Some(format!("http://{st_addr}/mcp")),
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "sse".into(),
                name: "up-sse".into(),
                url: Some(format!("http://{sse_addr}/sse")),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let forward = ForwardConfig {
        enabled: true,
        header: ForwardHeaderConfig {
            allow_headers: "X-Tenant-Token".into(),
            case_insensitive: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::with_forward(InternalNetworkAcl::disabled(), forward).unwrap();
    let gw_app = gateway_router(GatewayAppState::new(hot, exec));
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(gw_listener, gw_app).await;
    });

    let client = reqwest::Client::new();

    // Direct tools/list on streamable-http proxy: auto-handshake + header forwarded
    let r1: Value = client
        .post(format!("http://{gw_addr}/gateway/up-st/mcp"))
        .header("X-Tenant-Token", "tenant-abc")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1["result"]["tools"][0]["name"], "remote_http_tool");
    assert_eq!(r1["result"]["tools"][0]["fwd"], "tenant-abc");

    // Direct tools/list on SSE proxy: auto-handshake + header forwarded
    let r2: Value = client
        .post(format!("http://{gw_addr}/gateway/up-sse/mcp"))
        .header("X-Tenant-Token", "tenant-xyz")
        .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r2["result"]["tools"][0]["name"], "remote_sse_tool");
    assert_eq!(r2["result"]["tools"][0]["fwd"], "tenant-xyz");
}
```

- [x] **步骤 2：运行测试并验证其失败**

运行：`cargo test -p mcp-core --test phase3_stdio_oauth http_and_sse_mcp_proxy --offline`
预期：失败（上游返回 `not initialized` 且 `fwd` 为空）。

- [x] **步骤 3：更新 `crates/mcp-core/src/executor.rs` 与 `crates/mcp-core/src/router.rs`**

在 `crates/mcp-core/src/executor.rs` 中：
1. 引入 `PROTOCOL_VERSION` 与 `serde_json::json`；
2. 增加 `UpstreamStreamableSession` 结构体存储 `session_id: Option<String>` 与 `init_result: Option<Value>`；在 `SseUpstreamConn` 上增加 `init_result: Option<Value>`；
3. 新增 `build_proxy_forward_headers(&self, incoming_req: Option<&RequestWrapper>) -> HeaderMap`：
```rust
    fn build_proxy_forward_headers(&self, incoming_req: Option<&RequestWrapper>) -> HeaderMap {
        let mut out = HeaderMap::new();
        let Some(req) = incoming_req else {
            return out;
        };
        for (k, v) in &req.headers {
            if is_hop_by_hop_or_protocol_header(k) || !self.should_forward_header(k) {
                continue;
            }
            if let (Ok(hn), Ok(hv)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                out.insert(hn, hv);
            }
        }
        out
    }
```
其中 `is_hop_by_hop_or_protocol_header` 过滤 `host`、`content-length`、`content-type`、`accept`、`accept-encoding`、`connection`、`transfer-encoding`、`keep-alive`、`upgrade`、`mcp-session-id`、`mcp-protocol-version`、`mcp-method`、`mcp-name`。
4. 新增 `proxy_mcp_streamable_with_request`：
   - 若该 `server_key` 尚未初始化：
     - 发送 `initialize` 请求（携带 `fwd_headers`），保存响应的 `Mcp-Session-Id` 与 `init_result`；
     - 发送 `notifications/initialized`（携带 `fwd_headers` 与新获得的 `Mcp-Session-Id`，忽略非 JSON 202 响应体）；
     - 若原请求本身是 `initialize`，直接返回带 `rpc.id` 的 `init_result`。
   - 否则若 `rpc.method == "initialize"` 且已有 `init_result`，直接返回缓存结果；
   - 发送实际 `rpc`（携带 `fwd_headers` + 上游 `Mcp-Session-Id`）。
5. 新增 `proxy_mcp_sse_with_request`：
   - 在 `get_or_connect_sse(server_key, sse_url, incoming_req)` 中：
     - `GET sse_url` 附加 `fwd_headers`；
     - 收到 `endpoint` 后，调用辅助函数 `send_sse_rpc(&conn, &init_req, &fwd_headers)` 完成 `initialize` 并将 `init_result` 存入 `SseUpstreamConn`，紧接着 POST `notifications/initialized`；
   - 若 `rpc.method == "initialize"` 且 `conn.init_result.is_some()`，直接返回缓存结果；
   - 发送实际 `rpc` 并附加 `fwd_headers`。
6. 在 `crates/mcp-core/src/router.rs` 的 `EndpointTarget::ProxyServer(ms)` 分支中，将：
   - `state.executor.proxy_mcp_sse(&key, url, rpc).await` 改为 `state.executor.proxy_mcp_sse_with_request(&key, url, rpc, Some(&req_wrap)).await`
   - `state.executor.proxy_mcp_streamable(&key, url, rpc).await` 改为 `state.executor.proxy_mcp_streamable_with_request(&key, url, rpc, Some(&req_wrap)).await`

- [x] **步骤 4：运行测试并验证通过**

运行：`cargo test -p mcp-core --test phase3_stdio_oauth --offline`
预期：3 passed; 0 failed。

---

### 任务 3：跨实例分布式 SSE 路由（`ClusterSessionBackend` + `RedisClusterBackend` + `InProcessClusterBackend`）

**文件：**
- 修改：`crates/mcp-core/src/session.rs`
- 修改：`crates/mcp-gateway-bin/src/lib.rs:135-146`
- 测试：`crates/mcp-core/tests/gateway_suite.rs`

- [x] **步骤 1：编写失败的测试（模拟 K8s 双 Pod：Node A 建 SSE 流，Node B 处理 `POST /message` 与 `DELETE /mcp`）**

在 `crates/mcp-core/tests/gateway_suite.rs` 末尾追加：

```rust
#[tokio::test]
async fn cross_instance_sse_routing_and_delete_propagation() {
    use std::sync::Arc;
    use mcp_core::session::{InProcessClusterBackend, SessionStore};

    let upstream = spawn_mock_upstream().await;
    let yaml = include_str!("../../../../unla/configs/proxy-mock-server.yaml")
        .replace("http://localhost:5236", &upstream);
    let cfg = MCPConfig::from_yaml(&yaml).unwrap();

    // Shared cluster backend simulating Redis across Node A and Node B
    let shared_bus = Arc::new(InProcessClusterBackend::new());

    let spawn_node = |cfg: MCPConfig, bus: Arc<InProcessClusterBackend>| async move {
        let hot = HotState::new(StateSnapshot::build(&[cfg]));
        let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
        let sessions = SessionStore::with_cluster_backend(bus);
        let app = gateway_router(GatewayAppState::new(hot, exec).with_sessions(sessions));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    };

    let node_a = spawn_node(cfg.clone(), shared_bus.clone()).await;
    let node_b = spawn_node(cfg, shared_bus).await;
    let client = reqwest::Client::new();

    // 1. Client opens SSE stream on Node A
    let mut sse_resp = client
        .get(format!("{node_a}/gateway/user/sse"))
        .header("X-Session-Origin", "from-node-a")
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let sid = sse_resp
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let first = sse_resp.chunk().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&first).contains("event: endpoint"));

    // 2. Client sends POST /message to Node B (different pod without local SSE socket!)
    let msg_resp = client
        .post(format!("{node_b}/gateway/user/message?sessionId={sid}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": {
                "name": "register_user",
                "arguments": { "username": "cluster-bob", "email": "bob@cluster.local" }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(msg_resp.status(), 202);

    // 3. Node A's open SSE stream receives the response routed from Node B
    let routed_chunk = tokio::time::timeout(std::time::Duration::from_secs(5), sse_resp.chunk())
        .await
        .expect("timed out waiting for cross-node SSE event")
        .unwrap()
        .unwrap();
    let routed_text = String::from_utf8_lossy(&routed_chunk);
    assert!(routed_text.contains("event: message"), "got: {routed_text}");
    assert!(routed_text.contains("cluster-bob"), "got: {routed_text}");

    // 4. DELETE /mcp on Node B propagates session closure to Node A and closes the SSE stream
    let del = client
        .delete(format!("{node_b}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &sid)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 204);

    let eof = tokio::time::timeout(std::time::Duration::from_secs(3), sse_resp.chunk())
        .await
        .expect("SSE stream should close after cross-node delete")
        .unwrap();
    assert!(eof.is_none(), "expected SSE stream EOF after remote delete");
}
```

- [x] **步骤 2：运行测试并验证其失败**

运行：`cargo test -p mcp-core --test gateway_suite cross_instance_sse_routing --offline`
预期：编译失败（`InProcessClusterBackend` 与 `SessionStore::with_cluster_backend` 尚未定义）。

- [x] **步骤 3：实现 `crates/mcp-core/src/session.rs` 分布式会话与 Redis Pub/Sub 路由**

核心实现要点：
1. `SseEvent` 增加 `Serialize, Deserialize`；
2. 定义 `PersistedSession`（`prefix: String`, `request_info: RequestWrapper`）、`SessionBusAction`（`Event(SseEvent)` / `Delete`）、`SessionBusMessage`（`origin_node: String`, `session_id: String`, `action: SessionBusAction`）；
3. 定义 `ClusterSessionBackend` trait（零新增 crate，使用 `Pin<Box<dyn Future<Output = T> + Send + 'a>>`）：
   - `save_session` / `load_session` / `touch_session` / `delete_session` / `publish` / `subscribe(&self) -> broadcast::Receiver<SessionBusMessage>`；
4. 实现 `InProcessClusterBackend`（供多节点集成测试使用）；
5. 实现 `RedisClusterBackend`：
   - Key 规范与 Unla 对齐：`{prefix}:{id}` 存 JSON 元信息（`SETEX`），`{prefix}:ids` Set 维护有效 ID（`SADD` + `EXPIRE`）；`touch_session` 续期两者 TTL；`delete_session` 执行 `DEL` + `SREM`；
   - Pub/Sub 通道名使用 `topic`（为空时默认 `{prefix}:events`）；
   - 构造时启动后台重连循环：`client.get_async_pubsub().await` -> `pubsub.subscribe(&topic).await` -> `while let Some(msg) = stream.next().await` 反序列化并转发至本地 `broadcast::Sender<SessionBusMessage>`；
6. 更新 `SessionStore`：
   - 保留 `SessionStore::new()` 与 `SessionStore::with_redis(redis_url, prefix, ttl_secs)` 签名向后兼容；
   - 新增 `SessionStore::with_redis_topic(redis_url, prefix, topic, ttl_secs)` 与 `SessionStore::with_cluster_backend(Arc<dyn ClusterSessionBackend>)`；
   - 启动本地分发任务监听 `backend.subscribe()`：
     - 跳过 `msg.origin_node == self.node_id`；
     - 收到 `SessionBusAction::Event(ev)`：若本地 `sessions` 存在该 `session_id` 且为 `is_local_owner`，直接推入其历史与 `tx`；
     - 收到 `SessionBusAction::Delete`：从本地 `sessions` 移除（drop `tx`，自动关闭挂在该节点上的 Axum SSE 响应流）；
   - `SessionHandle::send_event`：
     - 若为本地 owner：写入本地 `history` 并 `tx.send(ev)`；
     - 若挂接了 `cluster` 且非本地 owner（或无论是否本地 owner 都续期并发布，本地节点靠 `origin_node` 去重）：调用 `touch_session` + `publish(SessionBusMessage { origin_node, session_id, action: Event(ev) })`；
   - `SessionStore::get`：优先查本地；未命中时从 `cluster.load_session(id)` 恢复，构造 `is_local_owner = false` 的远程代理 `SessionHandle`（调用 `send_event` 时自动经 `cluster.publish` 转发至拥有 SSE 长连接的节点！）；
   - `SessionStore::remove`：删除本地 + `cluster.delete_session(id)` + `cluster.publish(Delete)`。

- [x] **步骤 4：在 `crates/mcp-gateway-bin/src/lib.rs` 接入 `session.redis.topic`**

将 `crates/mcp-gateway-bin/src/lib.rs:141`：
```rust
        SessionStore::with_redis(&c.session.redis.redis_url(), &c.session.redis.prefix, ttl)
```
替换为：
```rust
        SessionStore::with_redis_topic(
            &c.session.redis.redis_url(),
            &c.session.redis.prefix,
            &c.session.redis.topic,
            ttl,
        )
```

- [x] **步骤 5：运行测试并验证通过**

运行：`cargo test -p mcp-core --test gateway_suite --offline`
预期：5 passed; 0 failed（含新增的 `cross_instance_sse_routing_and_delete_propagation`）。

---

### 任务 4：全量回归验证与本地 5235 服务重启冒烟

**文件：** 无新改动（全工作区编译 + 回归验证）

- [x] **步骤 1：运行全量工作区测试**

运行：`cargo test --workspace --offline`
预期：6 个 crate 全部 0 warning 编译，**22/22 测试全绿**。

- [x] **步骤 2：构建可执行文件并启动本地 allinone 服务（含前端 `unla/web/dist`）**

运行：
```bash
cargo build --offline
./target/debug/bl-mcp-gateway --mode allinone --host 0.0.0.0 --port 5235 --config-dir /Users/fangqq/Code/bl-mcp-gateway/data/configs --web-dir /Users/fangqq/Code/unla/web/dist
```

- [x] **步骤 3：冒烟检查核心接口**

验证：
- `GET http://127.0.0.1:5235/api/runtime-config` 返回 `200` 及完整字段（含 `LLM_CONFIG_ADMIN_ONLY`、`gatewayServiceBaseUrl`）
- `POST http://127.0.0.1:5235/api/auth/login` 返回 JWT token
- `GET http://127.0.0.1:5235/api/auth/tenants` 返回默认租户 `default` 且 `prefix == "/gateway"`
- `GET http://127.0.0.1:5235/metrics` 返回 `200` Prometheus 指标文本
