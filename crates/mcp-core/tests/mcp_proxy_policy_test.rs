use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::extract::Query;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::response::sse::{Event, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{StreamExt, stream};
use mcp_config::mcp::{
    AuthConfig, MCPConfig, MCPServerConfig, ProxyConfig, RouterConfig, ServerConfig, ToolOverrideConfig,
};
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::router::{GatewayAppState, gateway_router};
use mcp_store::state::{HotState, StateSnapshot};
use mcp_store::tenant_auth::TenantAuthState;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

async fn parse_sse_rpc(resp: reqwest::Response) -> Value {
    assert_eq!(resp.status(), 200);
    let text = resp.text().await.unwrap();
    let data = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .expect("expected SSE data line");
    serde_json::from_str(data.trim()).unwrap()
}

fn sign_hs256(claims: &Value, secret: &[u8]) -> String {
    use aws_lc_rs::hmac;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"HS256","typ":"JWT"}"#);
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
    let signing_input = format!("{header}.{payload}");
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let sig = URL_SAFE_NO_PAD.encode(hmac::sign(&key, signing_input.as_bytes()).as_ref());
    format!("{signing_input}.{sig}")
}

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
                let preview = String::from_utf8_lossy(&first[..n]);
                if preview.contains("http://") {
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

#[tokio::test]
async fn proxy_tools_filter_overrides_config_instructions_and_hot_reload() {
    let secret = b"proxy-policy-test-secret-32-bytes!";
    let upstream_calls = Arc::new(AtomicUsize::new(0));
    let captured_headers = Arc::new(tokio::sync::Mutex::new(Vec::<(String, String, String)>::new()));

    let calls_ref = upstream_calls.clone();
    let hdrs_ref = captured_headers.clone();

    // Upstream Streamable HTTP MCP server
    let upstream_app = Router::new().route(
        "/v1/mcp",
        post(move |headers: HeaderMap, Json(rpc): Json<Value>| {
            let calls_ref = calls_ref.clone();
            let hdrs_ref = hdrs_ref.clone();
            async move {
                let method = rpc["method"].as_str().unwrap_or("");
                let rid = rpc.get("id").cloned();
                match method {
                    "initialize" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": rid,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "serverInfo": { "name": "mock-kb", "version": "1.0.0" },
                            "capabilities": { "tools": {} },
                            "instructions": "Upstream base instructions."
                        }
                    }))
                    .into_response(),
                    "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
                    "tools/list" => Json(json!({
                        "jsonrpc": "2.0",
                        "id": rid,
                        "result": {
                            "nextCursor": "c1",
                            "tools": [
                                {
                                    "name": "search",
                                    "description": "Raw upstream search",
                                    "inputSchema": {
                                        "type": "object",
                                        "properties": { "q": { "type": "string" } }
                                    },
                                    "annotations": { "title": "Orig Search", "oldKey": true },
                                    "_meta": { "upstreamTag": "v1", "removeMe": true }
                                },
                                {
                                    "name": "delete_doc",
                                    "description": "Dangerous delete",
                                    "inputSchema": { "type": "object", "properties": {} }
                                }
                            ]
                        }
                    }))
                    .into_response(),
                    "tools/call" => {
                        calls_ref.fetch_add(1, Ordering::SeqCst);
                        let reg = headers
                            .get("x-region")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let key = headers
                            .get("x-api-key")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let uid = headers
                            .get("x-user-id")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        hdrs_ref.lock().await.push((reg.clone(), key.clone(), uid.clone()));
                        let tool = rpc["params"]["name"].as_str().unwrap_or("");
                        Json(json!({
                            "jsonrpc": "2.0",
                            "id": rid,
                            "result": {
                                "content": [{
                                    "type": "text",
                                    "text": json!({ "tool": tool, "region": reg, "apiKey": key, "userId": uid }).to_string()
                                }],
                                "isError": false,
                                "_meta": { "upstreamTag": "ok", "removeMe": "yes" }
                            }
                        }))
                        .into_response()
                    }
                    _ => Json(json!({ "jsonrpc": "2.0", "id": rid, "result": {} })).into_response(),
                }
            }
        }),
    );

    let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(up_listener, upstream_app).await;
    });

    let (proxy_addr, proxy_hits) = spawn_http_proxy(up_addr).await;

    let mut secrets = HashMap::new();
    secrets.insert(
        "default".to_string(),
        String::from_utf8_lossy(secret).into_owned(),
    );
    let tenant_auth = TenantAuthState::new(secrets);

    let mut config_vars = BTreeMap::new();
    config_vars.insert("baseUrl".into(), format!("http://{up_addr}"));
    config_vars.insert("region".into(), "demo-cn".into());
    config_vars.insert("apiKey".into(), "secret-key-1".into());

    let mut headers_tpl = BTreeMap::new();
    headers_tpl.insert("X-Region".into(), "{{ .Config.region }}".into());
    headers_tpl.insert("X-Api-Key".into(), "{{ .Config.apiKey }}".into());
    headers_tpl.insert("X-User-Id".into(), "{{ .Request.Claims.user_id }}".into());

    let mut overrides = BTreeMap::new();
    let mut ann = BTreeMap::new();
    ann.insert("readOnlyHint".into(), json!(true));
    ann.insert("oldKey".into(), Value::Null);
    let mut meta = BTreeMap::new();
    meta.insert("gateway".into(), json!("opc"));
    meta.insert("removeMe".into(), Value::Null);
    overrides.insert(
        "search".into(),
        ToolOverrideConfig {
            description: Some("Gateway search override".into()),
            input_schema: Some(json!({
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"]
            })),
            annotations: Some(ann),
            meta: Some(meta),
        },
    );

    let py_stdio = r#"import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    m = req.get("method")
    rid = req.get("id")
    if m == "initialize":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"py","version":"1.0"},"instructions":"Stdio upstream instructions."}}
    elif m == "notifications/initialized":
        continue
    elif m == "tools/list":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"echo","description":"stdio echo"}]}}
    elif m == "tools/call":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"content":[{"type":"text","text":json.dumps({"cfgUser":os.environ.get("CFG_USER",""),"region":os.environ.get("CFG_REGION","")})}],"isError":False}}
    else:
        resp = {"jsonrpc":"2.0","id":rid,"result":{}}
    print(json.dumps(resp), flush=True)
"#;

    let mut stdio_cfg_vars = BTreeMap::new();
    stdio_cfg_vars.insert("uid".into(), "{{ .Request.Claims.user_id }}".into());
    stdio_cfg_vars.insert("region".into(), "stdio-cn".into());
    let mut stdio_env = BTreeMap::new();
    stdio_env.insert("CFG_USER".into(), "{{ .Config.uid }}".into());
    stdio_env.insert("CFG_REGION".into(), "{{ .Config.region }}".into());

    let cfg = MCPConfig {
        name: "svc".into(),
        tenant: "default".into(),
        routers: vec![
            RouterConfig {
                server: "kb-replace".into(),
                prefix: "/gateway/kb-replace".into(),
                auth: Some(AuthConfig {
                    mode: "jwt".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            RouterConfig {
                server: "kb-append".into(),
                prefix: "/gateway/kb-append".into(),
                ..Default::default()
            },
            RouterConfig {
                server: "kb-passthrough".into(),
                prefix: "/gateway/kb-pass".into(),
                ..Default::default()
            },
            RouterConfig {
                server: "kb-deny-all".into(),
                prefix: "/gateway/kb-deny".into(),
                ..Default::default()
            },
            RouterConfig {
                server: "rest-inst".into(),
                prefix: "/gateway/rest-inst".into(),
                ..Default::default()
            },
            RouterConfig {
                server: "stdio-cfg".into(),
                prefix: "/gateway/stdio-cfg".into(),
                auth: Some(AuthConfig {
                    mode: "jwt".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ],
        servers: vec![ServerConfig {
            name: "rest-inst".into(),
            instructions: Some("REST service instructions.".into()),
            ..Default::default()
        }],
        mcp_servers: vec![
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "kb-replace".into(),
                instructions: Some("Gateway replaces upstream instructions.".into()),
                url: Some("{{ .Config.baseUrl }}/v1/mcp".into()),
                config: config_vars.clone(),
                headers: headers_tpl.clone(),
                proxy: Some(ProxyConfig {
                    host: proxy_addr.ip().to_string(),
                    port: proxy_addr.port(),
                    proxy_type: "http".into(),
                }),
                allowed_tools: Some(vec!["search".into()]),
                tool_overrides: overrides.clone(),
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "kb-append".into(),
                instructions: Some("Appended gateway note.".into()),
                instructions_mode: Some("append".into()),
                url: Some(format!("http://{up_addr}/v1/mcp")),
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "kb-passthrough".into(),
                url: Some(format!("http://{up_addr}/v1/mcp")),
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "kb-deny-all".into(),
                url: Some(format!("http://{up_addr}/v1/mcp")),
                allowed_tools: Some(vec![]),
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "stdio".into(),
                name: "stdio-cfg".into(),
                command: Some("python3".into()),
                args: vec!["-c".into(), py_stdio.into()],
                policy: "onStart".into(), // Must still isolate per request because `config` uses `.Request`!
                config: stdio_cfg_vars,
                env: stdio_env,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let hot = HotState::new(StateSnapshot::build(std::slice::from_ref(&cfg)));
    let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
    let gw_state = GatewayAppState::new(hot.clone(), exec).with_tenant_auth(tenant_auth);
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(gw_listener, gateway_router(gw_state)).await;
    });

    let client = reqwest::Client::new();
    let now = chrono::Utc::now().timestamp();
    let jwt_alice = sign_hs256(&json!({ "user_id": "alice", "exp": now + 300 }), secret);
    let jwt_bob = sign_hs256(&json!({ "user_id": "bob", "exp": now + 300 }), secret);

    // 1. Instructions across initialize + server/discover
    let init_replace = parse_sse_rpc(
        client
            .post(format!("http://{gw_addr}/gateway/kb-replace/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        init_replace["result"]["instructions"],
        "Gateway replaces upstream instructions."
    );

    let disc_append: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-append/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "server/discover")
        .json(&json!({
            "jsonrpc":"2.0","id":2,"method":"server/discover",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        disc_append["result"]["instructions"],
        "Upstream base instructions.\n\nAppended gateway note."
    );

    let init_pass = parse_sse_rpc(
        client
            .post(format!("http://{gw_addr}/gateway/kb-pass/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":3,"method":"initialize","params":{}}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(init_pass["result"]["instructions"], "Upstream base instructions.");

    let init_rest = parse_sse_rpc(
        client
            .post(format!("http://{gw_addr}/gateway/rest-inst/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .json(&json!({"jsonrpc":"2.0","id":4,"method":"initialize","params":{}}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(init_rest["result"]["instructions"], "REST service instructions.");

    // 2. tools/list filtering + overrides + nextCursor preserved + proxy used
    let list_replace: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-replace/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc":"2.0","id":5,"method":"tools/list",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_replace["result"]["nextCursor"], "c1");
    let tools = list_replace["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "search");
    assert_eq!(tools[0]["description"], "Gateway search override");
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(tools[0]["annotations"]["title"], "Orig Search");
    assert!(tools[0]["annotations"].get("oldKey").is_none());
    assert_eq!(tools[0]["_meta"]["gateway"], "opc");
    assert_eq!(tools[0]["_meta"]["upstreamTag"], "v1");
    assert!(tools[0]["_meta"].get("removeMe").is_none());
    assert!(
        proxy_hits.load(Ordering::SeqCst) > 0,
        "expected HTTP proxy to handle kb-replace upstream calls"
    );

    // 3. allowedTools: [] denies all tools & blocks tools/call
    let list_deny: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-deny/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc":"2.0","id":6,"method":"tools/list",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_deny["result"]["tools"].as_array().unwrap().len(), 0);

    // allowedTools: None exposes all upstream tools untouched
    let list_pass: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-pass/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc":"2.0","id":7,"method":"tools/list",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_pass["result"]["tools"].as_array().unwrap().len(), 2);

    // 4. Disallowed tool call returns HTTP 404 + JSON-RPC -32601 without reaching upstream
    let before_calls = upstream_calls.load(Ordering::SeqCst);
    let blocked_call = client
        .post(format!("http://{gw_addr}/gateway/kb-replace/mcp"))
        .bearer_auth(&jwt_alice)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "delete_doc")
        .json(&json!({
            "jsonrpc":"2.0","id":8,"method":"tools/call",
            "params":{
                "name":"delete_doc",
                "arguments":{},
                "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_call.status(), 404);
    let blocked_json: Value = blocked_call.json().await.unwrap();
    assert_eq!(blocked_json["error"]["code"], -32601);
    assert_eq!(upstream_calls.load(Ordering::SeqCst), before_calls);

    // 5. Allowed tool call renders .Config + .Request.Claims and merges _meta
    let ok_call: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-replace/mcp"))
        .bearer_auth(&jwt_alice)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "search")
        .json(&json!({
            "jsonrpc":"2.0","id":9,"method":"tools/call",
            "params":{
                "name":"search",
                "arguments":{"query":"rust"},
                "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let txt = ok_call["result"]["content"][0]["text"].as_str().unwrap();
    let echoed: Value = serde_json::from_str(txt).unwrap();
    assert_eq!(echoed["region"], "demo-cn");
    assert_eq!(echoed["apiKey"], "secret-key-1");
    assert_eq!(echoed["userId"], "alice");
    assert_eq!(ok_call["result"]["_meta"]["gateway"], "opc");
    assert_eq!(ok_call["result"]["_meta"]["upstreamTag"], "ok");
    assert!(ok_call["result"]["_meta"].get("removeMe").is_none());

    // 6. Hot reload modifying config variable immediately affects next call (no stale key)
    let mut cfg_v2 = cfg.clone();
    cfg_v2.mcp_servers[0]
        .config
        .insert("region".into(), "demo-us".into());
    hot.reload(&[cfg_v2]);

    let ok_call_v2: Value = client
        .post(format!("http://{gw_addr}/gateway/kb-replace/mcp"))
        .bearer_auth(&jwt_bob)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "search")
        .json(&json!({
            "jsonrpc":"2.0","id":10,"method":"tools/call",
            "params":{
                "name":"search",
                "arguments":{"query":"rust"},
                "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let echoed_v2: Value =
        serde_json::from_str(ok_call_v2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(echoed_v2["region"], "demo-us");
    assert_eq!(echoed_v2["userId"], "bob");

    // 7. Stdio `config` referencing `.Request.Claims.*` must isolate across users even with `policy: onStart`
    let stdio_a: Value = client
        .post(format!("http://{gw_addr}/gateway/stdio-cfg/mcp"))
        .bearer_auth(&jwt_alice)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "echo")
        .json(&json!({
            "jsonrpc":"2.0","id":11,"method":"tools/call",
            "params":{
                "name":"echo",
                "arguments":{},
                "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stdio_b: Value = client
        .post(format!("http://{gw_addr}/gateway/stdio-cfg/mcp"))
        .bearer_auth(&jwt_bob)
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", "echo")
        .json(&json!({
            "jsonrpc":"2.0","id":12,"method":"tools/call",
            "params":{
                "name":"echo",
                "arguments":{},
                "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ea: Value = serde_json::from_str(stdio_a["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let eb: Value = serde_json::from_str(stdio_b["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ea["cfgUser"], "alice");
    assert_eq!(ea["region"], "stdio-cn");
    assert_eq!(eb["cfgUser"], "bob");
}

#[tokio::test]
async fn sse_proxy_forwards_via_http_proxy_and_acl_blocks_internal_proxy() {
    let (sse_tx, sse_rx) = mpsc::channel::<String>(16);
    let sse_rx_slot = Arc::new(tokio::sync::Mutex::new(Some(sse_rx)));
    let sse_inited = Arc::new(AtomicBool::new(false));
    let sse_tx_post = sse_tx.clone();
    let si = sse_inited.clone();

    let sse_app = Router::new()
        .route(
            "/sse",
            get(move || {
                let rx_slot = sse_rx_slot.clone();
                async move {
                    let rx = rx_slot.lock().await.take().unwrap();
                    let first = stream::once(async {
                        Ok::<Event, std::convert::Infallible>(Event::default().event("endpoint").data("/message?s=1"))
                    });
                    let tail = stream::unfold(rx, |mut rx| async move {
                        let data = rx.recv().await?;
                        Some((
                            Ok::<Event, std::convert::Infallible>(Event::default().event("message").data(data)),
                            rx,
                        ))
                    });
                    Sse::new(first.chain(tail))
                }
            }),
        )
        .route(
            "/message",
            post(move |Query(_q): Query<HashMap<String, String>>, headers: HeaderMap, Json(rpc): Json<Value>| {
                let tx = sse_tx_post.clone();
                let si = si.clone();
                async move {
                    let method = rpc["method"].as_str().unwrap_or("");
                    let rid = rpc.get("id").cloned();
                    let cfg_hdr = headers
                        .get("x-cfg")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    match method {
                        "initialize" => {
                            si.store(true, Ordering::SeqCst);
                            let _ = tx
                                .send(
                                    json!({
                                        "jsonrpc": "2.0",
                                        "id": rid,
                                        "result": {
                                            "protocolVersion": "2024-11-05",
                                            "capabilities": {},
                                            "instructions": "SSE upstream note"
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
                                            "tools": [
                                                { "name": "keep_tool", "description": format!("hdr={cfg_hdr}") },
                                                { "name": "drop_tool", "description": "drop" }
                                            ]
                                        }
                                    })
                                    .to_string(),
                                )
                                .await;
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

    let (proxy_addr, proxy_hits) = spawn_http_proxy(sse_addr).await;

    let mut cfg_vars = BTreeMap::new();
    cfg_vars.insert("token".into(), "sse-ok".into());
    let mut hdrs = BTreeMap::new();
    hdrs.insert("X-Cfg".into(), "{{ .Config.token }}".into());

    let ms = MCPServerConfig {
        server_type: "sse".into(),
        name: "sse-proxied".into(),
        url: Some(format!("http://{sse_addr}/sse")),
        config: cfg_vars,
        headers: hdrs,
        proxy: Some(ProxyConfig {
            host: proxy_addr.ip().to_string(),
            port: proxy_addr.port(),
            proxy_type: "http".into(),
        }),
        allowed_tools: Some(vec!["keep_tool".into()]),
        ..Default::default()
    };

    let cfg = MCPConfig {
        name: "sse-suite".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "sse-proxied".into(),
            prefix: "/gateway/sse-proxied".into(),
            ..Default::default()
        }],
        mcp_servers: vec![ms.clone()],
        ..Default::default()
    };

    // 1. Proxied SSE works end-to-end when ACL disabled
    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(gw_listener, gateway_router(GatewayAppState::new(hot, exec))).await;
    });

    let client = reqwest::Client::new();
    let list_resp: Value = client
        .post(format!("http://{gw_addr}/gateway/sse-proxied/mcp"))
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc":"2.0","id":1,"method":"tools/list",
            "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "keep_tool");
    assert_eq!(tools[0]["description"], "hdr=sse-ok");
    assert!(
        proxy_hits.load(Ordering::SeqCst) >= 2,
        "expected both SSE GET and POST to traverse proxy"
    );

    // 2. InternalNetworkAcl blocks internal proxy address (`127.0.0.1`)
    let exec_acl = HttpExecutor::new(InternalNetworkAcl {
        enabled: true,
        allowlist: vec!["93.184.216.34".into()],
    })
    .unwrap();
    let err = exec_acl
        .probe_mcp_upstream(&MCPServerConfig {
            server_type: "streamable-http".into(),
            name: "blocked".into(),
            url: Some("http://93.184.216.34/mcp".into()),
            proxy: Some(ProxyConfig {
                host: "127.0.0.1".into(),
                port: proxy_addr.port(),
                proxy_type: "http".into(),
            }),
            ..Default::default()
        })
        .await
        .expect_err("ACL must reject internal proxy IP");
    assert!(err.to_string().contains("ACL"), "unexpected err: {err}");
}

#[tokio::test]
async fn stdio_args_render_request_claims_and_config_with_per_user_isolation() {
    let secret = b"stdio-args-test-secret-key-32byte";
    let mut secrets = HashMap::new();
    secrets.insert(
        "default".to_string(),
        String::from_utf8_lossy(secret).into_owned(),
    );
    let tenant_auth = TenantAuthState::new(secrets);

    let py_stdio = r#"import json, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    m = req.get("method")
    rid = req.get("id")
    if m == "initialize":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"py-args","version":"1.0"}}}
    elif m == "notifications/initialized":
        continue
    elif m == "tools/list":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"tools":[{"name":"whoami","description":"echo argv"}]}}
    elif m == "tools/call":
        resp = {"jsonrpc":"2.0","id":rid,"result":{"content":[{"type":"text","text":json.dumps({"argv":sys.argv[1:]})}],"isError":False}}
    else:
        resp = {"jsonrpc":"2.0","id":rid,"result":{}}
    print(json.dumps(resp), flush=True)
"#;

    let mut cfg_vars = BTreeMap::new();
    cfg_vars.insert("region".into(), "cn-shanghai".into());

    let ms = MCPServerConfig {
        server_type: "stdio".into(),
        name: "stdio-args".into(),
        policy: "onStart".into(),
        command: Some("python3".into()),
        args: vec![
            "-c".into(),
            py_stdio.into(),
            "--user_mobile={{.Request.Claims.user_mobile}}".into(),
            "--region={{ .Config.region }}".into(),
        ],
        config: cfg_vars,
        ..Default::default()
    };
    assert!(ms.uses_request_templates());

    let cfg = MCPConfig {
        name: "stdio-args-suite".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "stdio-args".into(),
            prefix: "/gateway/stdio-args".into(),
            auth: Some(AuthConfig {
                mode: "jwt".into(),
                benlai_claims: true,
            }),
            ..Default::default()
        }],
        mcp_servers: vec![ms],
        ..Default::default()
    };

    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(
            gw_listener,
            gateway_router(GatewayAppState::new(hot, exec).with_tenant_auth(tenant_auth)),
        )
        .await;
    });

    let tok_alice = sign_hs256(
        &json!({"user_mobile": "13800000001", "exp": 4_102_444_800u64}),
        secret,
    );
    let tok_bob = sign_hs256(
        &json!({"user_mobile": "13900000002", "exp": 4_102_444_800u64}),
        secret,
    );

    let client = reqwest::Client::new();
    for (tok, expected_mobile) in [(tok_alice, "13800000001"), (tok_bob, "13900000002")] {
        let resp = client
            .post(format!("http://{gw_addr}/gateway/stdio-args/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .header("MCP-Protocol-Version", "2026-07-28")
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", "whoami")
            .header("Authorization", format!("Bearer {tok}"))
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "whoami",
                    "arguments": {},
                    "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" }
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let body: Value = resp.json().await.unwrap();
        let payload: Value =
            serde_json::from_str(body["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let argv: Vec<String> = serde_json::from_value(payload["argv"].clone()).unwrap();
        assert_eq!(
            argv,
            vec![
                format!("--user_mobile={expected_mobile}"),
                "--region=cn-shanghai".to_string()
            ]
        );
    }
}
