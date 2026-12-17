use std::collections::BTreeMap;

use mcp_config::mcp::{AuthConfig, MCPConfig, MCPServerConfig, RouterConfig};
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::oauth::{OAuthStore, oauth_router};
use mcp_core::router::{GatewayAppState, gateway_router};
use mcp_store::state::{HotState, StateSnapshot};
use serde_json::{Value, json};
use tokio::net::TcpListener;

async fn parse_sse_rpc(resp: reqwest::Response) -> Value {
    assert_eq!(resp.status(), 200);
    let text = resp.text().await.unwrap();
    let data = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .expect("expected SSE data line");
    serde_json::from_str(data.trim()).unwrap()
}

#[tokio::test]
async fn stdio_proxy_and_oauth2_preauth_flow() {
    // Inline python3 STDIO MCP responder (reads 1 JSON-RPC line, writes 1 JSON-RPC line)
    let py_script = r#"import sys, json
for line in sys.stdin:
    req = json.loads(line)
    print(json.dumps({"jsonrpc":"2.0","id":req.get("id"),"result":{"echo":req.get("method")}}), flush=True)
"#;

    let cfg = MCPConfig {
        name: "stdio-oauth".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "py-stdio".into(),
            prefix: "/gateway/py".into(),
            sse_prefix: None,
            cors: None,
            auth: Some(AuthConfig {
                mode: "oauth2".into(),
                ..Default::default()
            }),
        }],
        mcp_servers: vec![MCPServerConfig {
            server_type: "stdio".into(),
            name: "py-stdio".into(),
            command: Some("python3".into()),
            args: vec!["-c".into(), py_script.into()],
            env: BTreeMap::new(),
            headers: BTreeMap::new(),
            url: None,
            policy: "onDemand".into(),
            preinstalled: false,
            ..Default::default()
        }],
        ..Default::default()
    };

    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap();
    let oauth = OAuthStore::new();
    let gw_state = GatewayAppState::new(hot, exec).with_oauth(oauth.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let app = gateway_router(gw_state).merge(oauth_router(oauth, base.clone()));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let client = reqwest::Client::new();

    // 1. Unauthenticated /mcp call rejected with 401 + WWW-Authenticate
    let unauth = client
        .post(format!("{base}/gateway/py/mcp"))
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"ping"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);
    assert!(unauth.headers().contains_key("www-authenticate"));

    // 2. OAuth2 dynamic register + client_credentials token
    let reg: Value = client
        .post(format!("{base}/oauth/register"))
        .json(&json!({"client_name":"test-cli","redirect_uris":["http://localhost/cb"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cid = reg["client_id"].as_str().unwrap();
    let csec = reg["client_secret"].as_str().unwrap();

    let tok: Value = client
        .post(format!("{base}/oauth/token"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=client_credentials&client_id={cid}&client_secret={csec}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let access_token = tok["access_token"].as_str().unwrap();

    // 3. Authenticated STDIO MCP call succeeds (initialize session then tools/list)
    let init_r = client
        .post(format!("{base}/gateway/py/mcp"))
        .bearer_auth(access_token)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(init_r.status(), 200);
    let py_sid = init_r
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let ok_resp = parse_sse_rpc(
        client
            .post(format!("{base}/gateway/py/mcp"))
            .bearer_auth(access_token)
            .header("Mcp-Session-Id", &py_sid)
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(ok_resp["result"]["echo"], "tools/list");

    // 4. Revoke token -> subsequent call rejected with 401; revoking unknown token returns 400 (`oauth.go:254-256`)
    let rev = client
        .post(format!("{base}/oauth/revoke"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!("token={access_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(rev.status(), 200);

    let rev_again = client
        .post(format!("{base}/oauth/revoke"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!("token={access_token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(rev_again.status(), 400);

    let after_rev = client
        .post(format!("{base}/gateway/py/mcp"))
        .bearer_auth(access_token)
        .header("Mcp-Session-Id", &py_sid)
        .json(&json!({"jsonrpc":"2.0","id":3,"method":"ping"}))
        .send()
        .await
        .unwrap();
    assert_eq!(after_rev.status(), 401);
    let err401: Value = after_rev.json().await.unwrap();
    assert_eq!(err401["error"], "invalid_token");

    // 5. OAuth2 client_secret_basic auth + Authorization Code + PKCE S256 + Refresh Token flow
    let basic_tok: Value = client
        .post(format!("{base}/oauth/token"))
        .basic_auth(cid, Some(csec))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("grant_type=client_credentials")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(basic_tok["access_token"].as_str().is_some_and(|s| !s.is_empty()));

    // 5b. Full PKCE S256 authorize -> authorization_code -> refresh_token
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use sha2::{Digest, Sha256};

    let verifier = "pkce-verifier-secret-string-0123456789";
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let no_redir = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let auth_resp = no_redir
        .post(format!("{base}/authorize"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!(
            "client_id={cid}&redirect_uri=http%3A%2F%2Flocalhost%2Fcb&response_type=code&state=st1&code_challenge={challenge}&code_challenge_method=S256"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(auth_resp.status(), 303);
    let loc = auth_resp.headers().get("location").unwrap().to_str().unwrap();
    let code = loc.split("code=").nth(1).unwrap().split('&').next().unwrap();

    let code_tok: Value = client
        .post(format!("{base}/token"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=authorization_code&code={code}&redirect_uri=http%3A%2F%2Flocalhost%2Fcb&client_id={cid}&client_secret={csec}&code_verifier={verifier}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(code_tok["access_token"].as_str().is_some_and(|s| !s.is_empty()));
    let rt = code_tok["refresh_token"].as_str().unwrap();

    let refreshed: Value = client
        .post(format!("{base}/token"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!(
            "grant_type=refresh_token&refresh_token={rt}&client_id={cid}&client_secret={csec}"
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(refreshed["access_token"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(refreshed["refresh_token"], rt);

    // 6. Prefix-spoofed redirect_uri and unknown client_id must be rejected
    let spoof = client
        .post(format!("{base}/oauth/authorize"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(format!(
            "client_id={cid}&redirect_uri=http%3A%2F%2Flocalhost%2Fcb.evil.com&response_type=code"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(spoof.status(), 400);

    let unknown_cli = client
        .post(format!("{base}/oauth/authorize"))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("client_id=does-not-exist&redirect_uri=http%3A%2F%2Flocalhost%2Fcb&response_type=code")
        .send()
        .await
        .unwrap();
    assert_eq!(unknown_cli.status(), 401);
}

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
            headers: BTreeMap::new(),
            url: None,
            policy: "onDemand".into(),
            preinstalled: false,
            ..Default::default()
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
    // 1. Downstream initialize creates gateway session (`serverInfo.name == "mcp-gateway"`, `streamable.go:439-441`)
    let init_http = client
        .post(format!("http://{addr}/gateway/strict-py/mcp"))
        .header("X-Api-Key", "tok-secret-42")
        .json(&json!({"jsonrpc":"2.0","id":8,"method":"initialize","params":{}}))
        .send()
        .await
        .unwrap();
    let sid = init_http
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let init_resp = parse_sse_rpc(init_http).await;
    assert_eq!(init_resp["result"]["serverInfo"]["name"], "mcp-gateway");

    // 2. tools/list auto-handshakes upstream STDIO process AND renders X-Api-Key into process env!
    let resp = parse_sse_rpc(
        client
            .post(format!("http://{addr}/gateway/strict-py/mcp"))
            .header("Mcp-Session-Id", &sid)
            .header("X-Api-Key", "tok-secret-42")
            .json(&json!({"jsonrpc":"2.0","id":7,"method":"tools/list"}))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert!(resp["error"].is_null(), "unexpected error: {resp}");
    assert_eq!(resp["result"]["tools"][0]["name"], "echo");
    assert_eq!(resp["result"]["tools"][0]["token"], "tok-secret-42");
}

#[tokio::test]
async fn http_and_sse_mcp_proxy_auto_handshake_and_header_forwarding() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::response::sse::{Event, Sse};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use futures_util::{StreamExt, stream};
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
                            "result": {
                                "protocolVersion": "2025-03-26",
                                "serverInfo": { "name": "up-streamable", "version": "1.0" },
                                "capabilities": {}
                            }
                        }))
                        .into_response()
                    }
                    "notifications/initialized" => {
                        s_notif.store(true, Ordering::SeqCst);
                        StatusCode::ACCEPTED.into_response()
                    }
                    "tools/list" => {
                        if !s_init.load(Ordering::SeqCst) || !s_notif.load(Ordering::SeqCst) {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": rid,
                                "error": { "code": -32002, "message": "not initialized" }
                            }))
                            .into_response()
                        } else {
                            Json(json!({
                                "jsonrpc": "2.0",
                                "id": rid,
                                "result": { "tools": [{ "name": "remote_http_tool", "fwd": fwd_tok }] }
                            }))
                            .into_response()
                        }
                    }
                    _ => Json(json!({"jsonrpc": "2.0", "id": rid, "result": {}})).into_response(),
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
                        Ok::<Event, std::convert::Infallible>(
                            Event::default().event("endpoint").data("/message"),
                        )
                    });
                    let tail = stream::unfold(rx, |mut rx| async move {
                        let data = rx.recv().await?;
                        Some((
                            Ok::<Event, std::convert::Infallible>(
                                Event::default().event("message").data(data),
                            ),
                            rx,
                        ))
                    });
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
                                    json!({
                                        "jsonrpc": "2.0",
                                        "id": rid,
                                        "result": { "protocolVersion": "2025-03-26", "capabilities": {} }
                                    })
                                    .to_string(),
                                )
                                .await;
                        }
                        "notifications/initialized" => {
                            sn.store(true, Ordering::SeqCst);
                        }
                        "tools/list" => {
                            let msg = if !si.load(Ordering::SeqCst) || !sn.load(Ordering::SeqCst) {
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": rid,
                                    "error": { "code": -32002, "message": "not initialized" }
                                })
                            } else {
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": rid,
                                    "result": { "tools": [{ "name": "remote_sse_tool", "fwd": fwd_tok }] }
                                })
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

    // Stateless 2026-07-28 tools/list on streamable-http proxy: auto-handshake + header forwarded
    let r1: Value = client
        .post(format!("http://{gw_addr}/gateway/up-st/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .header("X-Tenant-Token", "tenant-abc")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(r1["error"].is_null(), "unexpected error: {r1}");
    assert_eq!(r1["result"]["tools"][0]["name"], "remote_http_tool");
    assert_eq!(r1["result"]["tools"][0]["fwd"], "tenant-abc");

    // Stateless 2026-07-28 tools/list on SSE proxy: auto-handshake + header forwarded
    let r2: Value = client
        .post(format!("http://{gw_addr}/gateway/up-sse/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .header("X-Tenant-Token", "tenant-xyz")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(r2["error"].is_null(), "unexpected error: {r2}");
    assert_eq!(r2["result"]["tools"][0]["name"], "remote_sse_tool");
    assert_eq!(r2["result"]["tools"][0]["fwd"], "tenant-xyz");
}
