use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use mcp_apiserver::auth_store::AuthStore;
use mcp_apiserver::capabilities::CapabilitiesCache;
use mcp_apiserver::chat_store::ChatStore;
use mcp_apiserver::jwt::JwtService;
use mcp_apiserver::router::{ApiState, RuntimeWebConfig, apiserver_router};
use mcp_config::mcp::{MCPConfig, MCPServerConfig, ProxyConfig, RouterConfig, ToolOverrideConfig};
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::stdio::StdioPool;
use mcp_store::state::{HotState, StateSnapshot};
use mcp_store::store::MemoryStore;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

async fn spawn_http_proxy(target_addr: std::net::SocketAddr) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = hits.clone();

    tokio::spawn(async move {
        while let Ok((mut inbound, _)) = listener.accept().await {
            let hits = hits_clone.clone();
            tokio::spawn(async move {
                let mut first = [0u8; 4096];
                let n = match inbound.read(&mut first).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                if String::from_utf8_lossy(&first[..n]).contains("http://") {
                    hits.fetch_add(1, Ordering::SeqCst);
                }
                let Ok(mut outbound) = TcpStream::connect(target_addr).await else {
                    return;
                };
                if outbound.write_all(&first[..n]).await.is_err() {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
            });
        }
    });

    (proxy_addr, hits)
}

async fn spawn_mock_sse_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel::<String>(16);
    let rx_slot = Arc::new(tokio::sync::Mutex::new(Some(rx)));

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let tx = tx.clone();
            let rx_slot = rx_slot.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end = loop {
                    let Ok(n) = stream.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let first_line = head.lines().next().unwrap_or("");
                if first_line.starts_with("GET /sse") {
                    let hdr = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\nevent: endpoint\ndata: /message\n\n";
                    if stream.write_all(hdr.as_bytes()).await.is_err() {
                        return;
                    }
                    let Some(mut rx) = rx_slot.lock().await.take() else {
                        return;
                    };
                    while let Some(msg) = rx.recv().await {
                        let frame = format!("event: message\ndata: {msg}\n\n");
                        if stream.write_all(frame.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                } else if first_line.starts_with("POST /message") {
                    let content_len = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    let body_start = header_end + 4;
                    while buf.len() < body_start + content_len {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body_end = (body_start + content_len).min(buf.len());
                    if let Ok(rpc) = serde_json::from_slice::<Value>(&buf[body_start..body_end]) {
                        let method = rpc["method"].as_str().unwrap_or("");
                        let rid = rpc.get("id").cloned();
                        match method {
                            "initialize" => {
                                let _ = tx
                                    .send(
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": rid,
                                            "result": {
                                                "protocolVersion": "2024-11-05",
                                                "serverInfo": { "name": "sse-up", "version": "1.0" },
                                                "capabilities": {},
                                                "instructions": "SSE probe guide"
                                            }
                                        })
                                        .to_string(),
                                    )
                                    .await;
                            }
                            "tools/list" => {
                                let _ = tx
                                    .send(
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": rid,
                                            "result": {
                                                "tools": [{ "name": "sse_tool", "description": "from sse", "inputSchema": { "type": "object", "properties": {} } }]
                                            }
                                        })
                                        .to_string(),
                                    )
                                    .await;
                            }
                            _ => {}
                        }
                    }
                    let _ = stream
                        .write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n\r\n")
                        .await;
                }
            });
        }
    });

    addr
}

#[tokio::test]
async fn capabilities_cache_and_probe_endpoint_cover_http_sse_stdio_acl_and_rbac() {
    let streamable_app = Router::new().route(
        "/mcp",
        post(|headers: HeaderMap, Json(rpc): Json<Value>| async move {
            let method = rpc["method"].as_str().unwrap_or("");
            let rid = rpc.get("id").cloned();
            let reg = headers
                .get("x-region")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            match method {
                "initialize" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": rid,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "serverInfo": { "name": "kb-upstream", "version": "2.0" },
                        "capabilities": { "tools": {} },
                        "instructions": "Upstream KB guide"
                    }
                }))
                .into_response(),
                "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
                "tools/list" => Json(json!({
                    "jsonrpc": "2.0",
                    "id": rid,
                    "result": {
                        "tools": [
                            {
                                "name": "search",
                                "description": format!("upstream search ({reg})"),
                                "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } } }
                            },
                            {
                                "name": "delete",
                                "description": "upstream delete",
                                "inputSchema": { "type": "object", "properties": {} }
                            }
                        ]
                    }
                }))
                .into_response(),
                _ => Json(json!({ "jsonrpc": "2.0", "id": rid, "result": {} })).into_response(),
            }
        }),
    );

    let st_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let st_addr = st_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(st_listener, streamable_app).await;
    });

    let (proxy_addr, proxy_hits) = spawn_http_proxy(st_addr).await;

    let sse_addr = spawn_mock_sse_server().await;

    let mut cfg_vars = BTreeMap::new();
    cfg_vars.insert("region".into(), "ap-east".into());
    let mut hdrs = BTreeMap::new();
    hdrs.insert("X-Region".into(), "{{ .Config.region }}".into());

    let mut overrides = BTreeMap::new();
    overrides.insert(
        "search".into(),
        ToolOverrideConfig {
            description: Some("Overridden search".into()),
            ..Default::default()
        },
    );

    let ms_streamable = MCPServerConfig {
        server_type: "streamable-http".into(),
        name: "kb".into(),
        instructions: Some("Gateway note".into()),
        instructions_mode: Some("append".into()),
        url: Some(format!("http://{st_addr}/mcp")),
        config: cfg_vars,
        headers: hdrs,
        proxy: Some(ProxyConfig {
            host: proxy_addr.ip().to_string(),
            port: proxy_addr.port(),
            proxy_type: "http".into(),
        }),
        allowed_tools: Some(vec!["search".into()]),
        tool_overrides: overrides,
        ..Default::default()
    };

    let mcp_cfg = MCPConfig {
        name: "kb-svc".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "kb".into(),
            prefix: "/gateway/kb".into(),
            ..Default::default()
        }],
        mcp_servers: vec![ms_streamable.clone()],
        ..Default::default()
    };

    let store = Arc::new(MemoryStore::new());
    store.seed(vec![mcp_cfg.clone()]).await.unwrap();

    let auth = AuthStore::with_admin("admin", "secret-pass");
    auth.create_tenant("team-b".into(), "/team-b".into(), "Other".into())
        .await
        .unwrap();
    auth.create_user(
        "normal-user".into(),
        "pass".into(),
        "normal".into(),
        vec!["default".into()],
    )
    .await
    .unwrap();

    let exec = Arc::new(HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap());
    let stdio = StdioPool::new();
    let capabilities = CapabilitiesCache::new(Duration::from_secs(30), exec, stdio);
    let state = ApiState {
        store,
        hot_state: HotState::new(StateSnapshot::build(&[mcp_cfg])),
        tenant_auth: mcp_store::tenant_auth::TenantAuthState::default(),
        auth,
        jwt: JwtService::new(b"test-jwt-secret-key-32-bytes-long", 3600),
        chat: ChatStore::new(),
        runtime_cfg: RuntimeWebConfig::default(),
        capabilities: Some(capabilities),
        notifier: None,
    };

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, apiserver_router(state)).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // Unauthenticated probe -> 401
    let unauth = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .json(&json!({ "server": ms_streamable }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    let login_normal: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"normal-user","password":"pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let normal_tok = login_normal["token"].as_str().unwrap();

    // 1. Capabilities endpoint applies allowedTools + toolOverrides + append instructions + proxy
    let caps: Value = client
        .get(format!("{base}/api/mcp/capabilities/default/kb-svc"))
        .bearer_auth(normal_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cap_data = &caps["data"];
    assert_eq!(cap_data["instructions"], "Upstream KB guide\n\nGateway note");
    let cap_tools = cap_data["tools"].as_array().unwrap();
    assert_eq!(cap_tools.len(), 1);
    assert_eq!(cap_tools[0]["name"], "search");
    assert_eq!(cap_tools[0]["description"], "Overridden search");
    assert!(proxy_hits.load(Ordering::SeqCst) > 0);

    // 2. Probe unauthorized tenant -> 403
    let forbidden_probe = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .bearer_auth(normal_tok)
        .json(&json!({ "tenant": "team-b", "server": ms_streamable }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_probe.status(), 403);

    // 3. Probe invalid config (stdio + proxy) -> 400
    let bad_probe = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .bearer_auth(normal_tok)
        .json(&json!({
            "tenant": "default",
            "server": {
                "type": "stdio",
                "name": "bad",
                "command": "python3",
                "proxy": { "type": "http", "host": "127.0.0.1", "port": 8080 }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_probe.status(), 400);

    // 4. Probe Streamable HTTP returns RAW upstream tools (unfiltered, un-overridden) + upstreamInstructions
    let mut probe_req_srv = ms_streamable.clone();
    probe_req_srv
        .headers
        .insert("X-Req-User".into(), "{{ .Request.Claims.user_id }}".into());
    let st_probe: Value = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .bearer_auth(normal_tok)
        .json(&json!({ "tenant": "default", "server": probe_req_srv }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_probe["status"], "success");
    let st_data = &st_probe["data"];
    assert_eq!(st_data["upstreamInstructions"], "Upstream KB guide");
    assert_eq!(st_data["serverInfo"]["name"], "kb-upstream");
    let raw_tools = st_data["tools"].as_array().unwrap();
    assert_eq!(raw_tools.len(), 2);
    assert_eq!(raw_tools[0]["description"], "upstream search ({{ .Config.region }})");
    assert_eq!(raw_tools[1]["name"], "delete");
    assert!(
        !st_data["warnings"].as_array().unwrap().is_empty(),
        "expected warning when .Request.* templates are present"
    );

    // 5. Probe SSE upstream
    let sse_probe: Value = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .bearer_auth(normal_tok)
        .json(&json!({
            "tenant": "default",
            "server": {
                "type": "sse",
                "name": "sse-probe",
                "url": format!("http://{sse_addr}/sse")
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sse_probe["data"]["upstreamInstructions"], "SSE probe guide");
    assert_eq!(sse_probe["data"]["tools"][0]["name"], "sse_tool");

    // 6. Probe STDIO upstream
    let py_stdio = r#"import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    m = req.get("method")
    rid = req.get("id")
    if m == "initialize":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"stdio-probe","version":"0.1"},"instructions":"Stdio guide"}}
    elif m == "notifications/initialized":
        continue
    elif m == "tools/list":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"local_op","description":os.environ.get("TAG",""),"inputSchema":{"type":"object","properties":{}}}]}}
    else:
        resp = {"jsonrpc":"2.0","id":rid,"result":{}}
    print(json.dumps(resp), flush=True)
"#;
    let mut cfg_stdio: BTreeMap<String, String> = BTreeMap::new();
    cfg_stdio.insert("tag".into(), "probe-env-ok".into());
    let mut env_stdio: BTreeMap<String, String> = BTreeMap::new();
    env_stdio.insert("TAG".into(), "{{ .Config.tag }}".into());
    let stdio_probe: Value = client
        .post(format!("{base}/api/mcp/servers/probe"))
        .bearer_auth(normal_tok)
        .json(&json!({
            "tenant": "default",
            "server": {
                "type": "stdio",
                "name": "stdio-probe",
                "command": "python3",
                "args": ["-c", py_stdio],
                "config": cfg_stdio,
                "env": env_stdio
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stdio_probe["data"]["upstreamInstructions"], "Stdio guide");
    assert_eq!(stdio_probe["data"]["tools"][0]["name"], "local_op");
    assert_eq!(stdio_probe["data"]["tools"][0]["description"], "{{ .Config.tag }}");

    // 7. Probe respects InternalNetworkAcl -> 403
    let acl_cap = CapabilitiesCache::new(
        Duration::from_secs(10),
        Arc::new(
            HttpExecutor::new(InternalNetworkAcl {
                enabled: true,
                allowlist: Vec::new(),
            })
            .unwrap(),
        ),
        StdioPool::new(),
    );
    let acl_state = ApiState {
        store: Arc::new(MemoryStore::new()),
        hot_state: HotState::default(),
        tenant_auth: mcp_store::tenant_auth::TenantAuthState::default(),
        auth: AuthStore::with_admin("admin", "secret-pass"),
        jwt: JwtService::new(b"test-jwt-secret-key-32-bytes-long", 3600),
        chat: ChatStore::new(),
        runtime_cfg: RuntimeWebConfig::default(),
        capabilities: Some(acl_cap),
        notifier: None,
    };
    let acl_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let acl_addr = acl_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(acl_listener, apiserver_router(acl_state)).await;
    });
    let acl_base = format!("http://{acl_addr}");
    let acl_login: Value = client
        .post(format!("{acl_base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let acl_tok = acl_login["token"].as_str().unwrap();
    let acl_res = client
        .post(format!("{acl_base}/api/mcp/servers/probe"))
        .bearer_auth(acl_tok)
        .json(&json!({
            "tenant": "default",
            "server": {
                "type": "streamable-http",
                "name": "internal",
                "url": format!("http://{st_addr}/mcp")
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(acl_res.status(), 403);
}
