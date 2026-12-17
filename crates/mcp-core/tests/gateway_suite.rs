use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use mcp_config::mcp::MCPConfig;
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::router::{GatewayAppState, gateway_router};
use mcp_store::state::{HotState, StateSnapshot};
use serde_json::{Value, json};
use tokio::net::TcpListener;

async fn spawn_mock_upstream() -> String {
    let app = Router::new()
        .route(
            "/users",
            post(|Json(body): Json<Value>| async move {
                Json(json!({
                    "id": "u-99",
                    "username": body["username"],
                    "email": body["email"],
                    "createdAt": "2026-12-04T00:00:00Z"
                }))
            }),
        )
        .route(
            "/users/email/{email}",
            get(|Path(email): Path<String>| async move {
                Json(json!({
                    "id": "u-99",
                    "username": "alice",
                    "email": email,
                    "createdAt": "2026-12-04T00:00:00Z"
                }))
            }),
        )
        .route(
            "/avatar.png",
            get(|| async move {
                let mut headers = HeaderMap::new();
                headers.insert("content-type", "image/png".parse().unwrap());
                (StatusCode::OK, headers, vec![0x89u8, 0x50, 0x4e, 0x47]).into_response()
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

async fn parse_sse_json(resp: reqwest::Response) -> Value {
    assert_eq!(resp.status(), 200);
    assert!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.contains("text/event-stream")),
        "stateful POST /mcp must return text/event-stream matching Unla response.go:163"
    );
    let text = resp.text().await.unwrap();
    let line = text
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .expect("expected SSE data line");
    serde_json::from_str(line.trim()).expect("expected valid JSON-RPC inside SSE data")
}

async fn spawn_gateway(cfg: MCPConfig, acl: InternalNetworkAcl) -> String {
    let hot = HotState::new(StateSnapshot::build(&[cfg]));
    let exec = HttpExecutor::new(acl).unwrap();
    let app = gateway_router(GatewayAppState::new(hot, exec));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn streamable_http_and_rest_to_mcp_end_to_end() {
    let upstream = spawn_mock_upstream().await;
    let yaml =
        include_str!("../../../configs/proxy-mock-server.yaml").replace("http://localhost:5236", &upstream);
    let mut cfg = MCPConfig::from_yaml(&yaml).unwrap();
    // Add an image tool to verify ImageHandler response chain
    let mut img_tool = cfg.tools[0].clone();
    img_tool.name = "get_avatar".into();
    img_tool.method = "GET".into();
    img_tool.endpoint = format!("{upstream}/avatar.png");
    img_tool.args.clear();
    img_tool.request_body.clear();
    img_tool.response_body.clear();
    cfg.tools.push(img_tool);
    cfg.servers[0].allowed_tools.push("get_avatar".into());

    let gw = spawn_gateway(cfg, InternalNetworkAcl::disabled()).await;
    let client = reqwest::Client::new();

    // 1. initialize (creates stateful session and returns text/event-stream + Mcp-Session-Id)
    let init_resp = client
        .post(format!("{gw}/gateway/user/mcp"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_resp.status(), 200);
    let session_id = init_resp
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let init_body = parse_sse_json(init_resp).await;
    assert_eq!(init_body["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(init_body["result"]["serverInfo"]["name"], "mcp-gateway");
    assert_eq!(init_body["result"]["capabilities"]["experimental"], json!({}));

    // 1b. Re-initializing an active session fails with 400 -32600 (`streamable.go:150-153`)
    let dup_init = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &session_id)
        .json(&json!({ "jsonrpc": "2.0", "id": 11, "method": "initialize", "params": {} }))
        .send()
        .await
        .unwrap();
    assert_eq!(dup_init.status(), 400);
    let dup_body: Value = dup_init.json().await.unwrap();
    assert_eq!(dup_body["error"]["code"], -32600);

    // 1c. Non-initialize without valid Mcp-Session-Id returns 404 -32001 (`streamable.go:176-181`)
    let no_sess = client
        .post(format!("{gw}/gateway/user/mcp"))
        .json(&json!({ "jsonrpc": "2.0", "id": 12, "method": "tools/list" }))
        .send()
        .await
        .unwrap();
    assert_eq!(no_sess.status(), 404);
    let no_sess_body: Value = no_sess.json().await.unwrap();
    assert_eq!(no_sess_body["error"]["code"], -32001);

    // 2. tools/list
    let list_resp = parse_sse_json(
        client
            .post(format!("{gw}/gateway/user/mcp"))
            .header("Mcp-Session-Id", &session_id)
            .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert!(list_resp["result"]["tools"].as_array().unwrap().len() >= 4);

    // 3. tools/call register_user (REST-to-MCP with Go template requestBody & responseBody)
    let call_resp = parse_sse_json(
        client
            .post(format!("{gw}/gateway/user/mcp"))
            .header("Mcp-Session-Id", &session_id)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "register_user",
                    "arguments": { "username": "alice", "email": "alice@example.com" }
                }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(call_resp["result"]["isError"], false);
    let text = call_resp["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["id"], "u-99");
    assert_eq!(parsed["username"], "alice");

    // 3b. Unknown tool returns HTTP 404 with -32601 (`tool.go:605`)
    let unk_tool = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &session_id)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 30,
            "method": "tools/call",
            "params": { "name": "does_not_exist", "arguments": {} }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(unk_tool.status(), 404);
    let unk_body: Value = unk_tool.json().await.unwrap();
    assert_eq!(unk_body["error"]["code"], -32601);

    // 4. tools/call get_avatar (ImageHandler response chain)
    let img_resp = parse_sse_json(
        client
            .post(format!("{gw}/gateway/user/mcp"))
            .header("Mcp-Session-Id", &session_id)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "get_avatar", "arguments": {} }
            }))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(img_resp["result"]["content"][0]["type"], "image");
    assert_eq!(img_resp["result"]["content"][0]["mimeType"], "image/png");
    assert_eq!(img_resp["result"]["isError"], false);

    // 5. DELETE /mcp terminates session with 200 OK (`streamable.go:379`)
    let del_resp = client
        .delete(format!("{gw}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &session_id)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), 200);
}

#[tokio::test]
async fn sse_transport_and_internal_network_acl() {
    let upstream = spawn_mock_upstream().await;
    let yaml =
        include_str!("../../../configs/proxy-mock-server.yaml").replace("http://localhost:5236", &upstream);
    let cfg = MCPConfig::from_yaml(&yaml).unwrap();

    // Enable SSRF ACL without allowlist -> loopback upstream must be blocked
    let acl = InternalNetworkAcl {
        enabled: true,
        allowlist: vec![],
    };
    let gw = spawn_gateway(cfg, acl).await;
    let client = reqwest::Client::new();

    // Connect SSE and read first `endpoint` event
    let mut sse_resp = client.get(format!("{gw}/gateway/user/sse")).send().await.unwrap();
    assert_eq!(sse_resp.status(), 200);
    let sid = sse_resp
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let first_chunk = sse_resp.chunk().await.unwrap().unwrap();
    let first_text = String::from_utf8_lossy(&first_chunk);
    assert!(first_text.contains("event: endpoint"));
    assert!(first_text.contains(&format!("/gateway/user/message?sessionId={sid}")));

    // POST /message with ACL blocking loopback
    let msg_resp = client
        .post(format!("{gw}/gateway/user/message?sessionId={sid}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "get_user_by_email",
                "arguments": { "email": "bob@example.com" }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(msg_resp.status(), 202);

    let event_chunk = sse_resp.chunk().await.unwrap().unwrap();
    let event_text = String::from_utf8_lossy(&event_chunk);
    assert!(event_text.contains("forbidden by internal network ACL"));
}

#[tokio::test]
async fn acl_cidr_and_metrics_endpoint() {
    let acl = InternalNetworkAcl {
        enabled: true,
        allowlist: vec!["10.20.0.0/16".into()],
    };
    assert!(acl.check_url("http://10.20.1.5:8080/api").is_ok());
    assert!(acl.check_url("http://10.21.1.5:8080/api").is_err());
    // IPv4-mapped IPv6 and CGNAT 100.64.0.0/10 must be blocked
    assert!(acl.check_url("http://[::ffff:10.0.0.1]:8080/api").is_err());
    assert!(acl.check_url("http://100.64.1.1:8080/api").is_err());

    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let cfg = MCPConfig::from_yaml(yaml).unwrap();
    let gw = spawn_gateway(cfg, InternalNetworkAcl::disabled()).await;

    let client = reqwest::Client::new();
    let _ = client
        .post(format!("{gw}/gateway/user/mcp"))
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
        .send()
        .await
        .unwrap();
    let metrics_resp = client.get(format!("{gw}/metrics")).send().await.unwrap();
    assert_eq!(metrics_resp.status(), 200);
    let metrics_body = metrics_resp.text().await.unwrap();
    assert!(metrics_body.contains("mcp_gateway_http_requests_total"));
    assert!(metrics_body.contains("mcp_gateway_mcp_requests_total"));
}

#[tokio::test]
async fn modern_stateless_20260728_prompts_and_canonical_headers() {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use mcp_config::mcp::{PromptArgument, PromptConfig, PromptResponse, PromptResponseContent};

    let upstream = spawn_mock_upstream().await;
    let yaml =
        include_str!("../../../configs/proxy-mock-server.yaml").replace("http://localhost:5236", &upstream);
    let mut cfg = MCPConfig::from_yaml(&yaml).unwrap();
    cfg.prompts.push(PromptConfig {
        name: "greet".into(),
        description: "Greeting prompt".into(),
        arguments: vec![PromptArgument {
            name: "who".into(),
            description: "Recipient".into(),
            required: true,
        }],
        prompt_response: vec![PromptResponse {
            role: "user".into(),
            content: PromptResponseContent {
                content_type: "text".into(),
                text: "Hello, {who}!".into(),
            },
        }],
    });
    let gw = spawn_gateway(cfg, InternalNetworkAcl::disabled()).await;
    let client = reqwest::Client::new();

    // 1. Stateless server/discover with full canonical 2026-07-28 headers (`streamable_modern_test.go:47-65`)
    let discover_http = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "server/discover")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(discover_http.status(), 200);
    assert!(discover_http.headers().get("Mcp-Session-Id").is_none());
    let discover: Value = discover_http.json().await.unwrap();
    assert_eq!(discover["result"]["resultType"], "complete");
    assert_eq!(discover["result"]["supportedVersions"], json!(["2026-07-28"]));
    assert_eq!(discover["result"]["ttlMs"], 60_000);
    assert_eq!(discover["result"]["cacheScope"], "private");
    assert_eq!(
        discover["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "mcp-gateway"
    );

    // 1b. Stateless tools/list without session returns JSON with resultType/ttlMs/cacheScope
    let list_modern: Value = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_modern["result"]["resultType"], "complete");
    assert_eq!(list_modern["result"]["ttlMs"], 60_000);
    assert_eq!(list_modern["result"]["cacheScope"], "private");
    assert!(!list_modern["result"]["tools"].as_array().unwrap().is_empty());

    // 2. Stateless mode rejects `initialize` with 404 -32601
    let init_rej = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "initialize")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_rej.status(), 404);

    // 3. Missing Mcp-Method header returns 400 with -32020 (`streamable_modern_test.go:131-143`)
    let missing_method = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "prompts/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_method.status(), 400);
    let missing_body: Value = missing_method.json().await.unwrap();
    assert_eq!(missing_body["error"]["code"], -32020);

    // 3b. Unsupported io.modelcontextprotocol/protocolVersion returns 400 with -32022
    let bad_ver = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2099-01-01")
        .header("Mcp-Method", "tools/list")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2099-01-01" } }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_ver.status(), 400);
    let bad_ver_body: Value = bad_ver.json().await.unwrap();
    assert_eq!(bad_ver_body["error"]["code"], -32022);

    // 3c. GET/DELETE /mcp without Mcp-Session-Id returns 405 with Allow: POST
    let get_no_sid = client.get(format!("{gw}/gateway/user/mcp")).send().await.unwrap();
    assert_eq!(get_no_sid.status(), 405);
    assert_eq!(get_no_sid.headers().get("allow").unwrap(), "POST");
    let del_no_sid = client
        .delete(format!("{gw}/gateway/user/mcp"))
        .send()
        .await
        .unwrap();
    assert_eq!(del_no_sid.status(), 405);

    // 4. prompts/get in stateless mode with base64-encoded Mcp-Name substitutes {who} placeholder
    let encoded_name = format!("=?base64?{}?=", STANDARD.encode("greet"));
    let prompt_resp: Value = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "prompts/get")
        .header("Mcp-Name", encoded_name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "prompts/get",
            "params": {
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" },
                "name": "greet",
                "arguments": { "who": "Unla" }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        prompt_resp["result"]["messages"][0]["content"]["text"],
        "Hello, Unla!"
    );

    // 5. resources/list & resources/read (Unla returns empty contents array)
    let res_list: Value = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "resources/list")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "resources/list",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_list["result"]["resources"], json!([]));

    let res_read: Value = client
        .post(format!("{gw}/gateway/user/mcp"))
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "resources/read")
        .header("Mcp-Name", "file:///demo")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "resources/read",
            "params": {
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" },
                "uri": "file:///demo"
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_read["result"]["contents"], json!([]));
}

#[tokio::test]
async fn cross_instance_sse_routing_and_delete_propagation() {
    use mcp_core::session::{InProcessClusterBackend, SessionStore};
    use std::sync::Arc;

    let upstream = spawn_mock_upstream().await;
    let yaml =
        include_str!("../../../configs/proxy-mock-server.yaml").replace("http://localhost:5236", &upstream);
    let mut cfg = MCPConfig::from_yaml(&yaml).unwrap();
    // Echo the initial SSE connection header into the register_user response via responseBody template
    cfg.tools[0].response_body =
        r#"{"id":"{{.Response.Data.id}}","username":"{{.Response.Data.username}}","origin":"{{.Request.Headers.X-Session-Origin}}"}"#.into();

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

    // 1. Client opens SSE stream on Node A with custom session header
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

    // 3. Node A's open SSE stream receives the response routed from Node B, with Node A's initial header preserved!
    let routed_chunk = tokio::time::timeout(std::time::Duration::from_secs(5), sse_resp.chunk())
        .await
        .expect("timed out waiting for cross-node SSE event")
        .unwrap()
        .unwrap();
    let routed_text = String::from_utf8_lossy(&routed_chunk);
    assert!(routed_text.contains("event: message"), "got: {routed_text}");
    assert!(routed_text.contains("cluster-bob"), "got: {routed_text}");
    assert!(routed_text.contains("from-node-a"), "got: {routed_text}");

    // 4. DELETE /mcp on Node B propagates session closure to Node A and closes the SSE stream cleanly (`streamable.go:379` -> 200 OK)
    let del = client
        .delete(format!("{node_b}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &sid)
        .send()
        .await
        .unwrap();
    assert_eq!(del.status(), 200);

    let eof = tokio::time::timeout(std::time::Duration::from_secs(3), sse_resp.chunk())
        .await
        .expect("SSE stream should close after cross-node delete")
        .unwrap();
    assert!(eof.is_none(), "expected SSE stream EOF after remote delete");
}

#[test]
fn decodes_chained_content_encodings_and_truncates_utf8_safely() {
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder};
    use mcp_core::executor::{decode_content_encodings, truncate_utf8};
    use std::io::Write;

    let original = b"hello chained mcp response payload!".to_vec();

    // 1. gzip then zstd (Content-Encoding: gzip, zstd) -> decoded in reverse order
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&original).unwrap();
    let gz_bytes = gz.finish().unwrap();
    let zstd_bytes = zstd::stream::encode_all(&gz_bytes[..], 1).unwrap();
    let decoded = decode_content_encodings(zstd_bytes, "gzip, zstd").unwrap();
    assert_eq!(decoded, original);

    // 2. Raw deflate fallback (RFC 1951)
    let mut raw_def = DeflateEncoder::new(Vec::new(), Compression::default());
    raw_def.write_all(&original).unwrap();
    let raw_bytes = raw_def.finish().unwrap();
    assert_eq!(decode_content_encodings(raw_bytes, "deflate").unwrap(), original);

    // 3. UTF-8 boundary-safe truncation (Chinese multi-byte characters)
    let s = "你好世界abc";
    let t = truncate_utf8(s, 7); // "你好" = 6 bytes, 7th byte is inside '世'
    assert_eq!(t, "你好");
}

#[tokio::test]
async fn forward_header_logic_matches_unla_1_to_1() {
    use mcp_config::app::{ForwardConfig, ForwardHeaderConfig, ForwardMcpArgConfig};
    use mcp_config::mcp::{ServerConfig, ToolConfig};
    use mcp_template::context::RequestWrapper;
    use serde_json::Map;
    use std::collections::BTreeMap;

    // Echo downstream server returning all received HTTP headers
    let echo_app = Router::new().route(
        "/echo",
        get(|headers: HeaderMap| async move {
            let mut m = serde_json::Map::new();
            for (k, v) in &headers {
                if let Ok(s) = v.to_str() {
                    m.insert(k.as_str().to_string(), Value::String(s.to_string()));
                }
            }
            Json(Value::Object(m))
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, echo_app).await;
    });

    let srv = ServerConfig {
        name: "s".into(),
        ..Default::default()
    };
    let mut tool_headers = BTreeMap::new();
    tool_headers.insert("X-Tool-Win".into(), "from-tool".into());
    let tool = ToolConfig {
        name: "echo".into(),
        method: "GET".into(),
        endpoint: format!("http://{addr}/echo"),
        headers: tool_headers,
        response_body: "{{.Response.Body}}".into(),
        ..Default::default()
    };

    // 1. forward.enabled == false: backward compatibility forwards ALL incoming app headers,
    //    and tool.headers ALWAYS wins on conflict (`tool.go:137-139, 198-212`).
    let exec_disabled = HttpExecutor::with_forward(
        InternalNetworkAcl::disabled(),
        ForwardConfig {
            enabled: false,
            header: ForwardHeaderConfig {
                ignore_headers: "x-pass".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!exec_disabled.should_ignore_header("x-pass"));
    let mut req1 = RequestWrapper::default();
    req1.insert_header("X-Pass", "val1".into());
    req1.insert_header("X-Tool-Win", "from-client".into());
    let res1 = exec_disabled
        .execute_rest_tool(&srv, &tool, Map::new(), req1)
        .await
        .unwrap();
    let text1 = match &res1.content[0] {
        mcp_core::protocol::ContentItem::Text { text } => text,
        _ => panic!("expected text"),
    };
    let hdrs1: Value = serde_json::from_str(text1).unwrap();
    assert_eq!(hdrs1["x-pass"], "val1");
    assert_eq!(hdrs1["x-tool-win"], "from-tool");

    // 2. forward.enabled == true with allow_headers + override_existing=true + mcp_arg:
    //    - allow_headers exclusively filters incoming headers
    //    - override_existing lets mcp_arg override existing incoming header
    //    - tool.headers STILL wins over incoming/mcp_arg headers (`tool.go:205-212, 555-563`)
    let exec_enabled = HttpExecutor::with_forward(
        InternalNetworkAcl::disabled(),
        ForwardConfig {
            enabled: true,
            mcp_arg: ForwardMcpArgConfig {
                key_for_header: "_headers".into(),
            },
            header: ForwardHeaderConfig {
                allow_headers: "X-Allow, X-Tool-Win".into(),
                ignore_headers: "X-Allow".into(), // ignored because allow_headers is non-empty!
                override_existing: true,
                case_insensitive: true,
            },
        },
    )
    .unwrap();
    assert!(!exec_enabled.should_ignore_header("x-allow"));
    assert!(exec_enabled.should_ignore_header("x-drop"));
    let mut req2 = RequestWrapper::default();
    req2.insert_header("X-Allow", "orig".into());
    req2.insert_header("X-Drop", "secret".into());
    req2.insert_header("X-Tool-Win", "from-client".into());
    let mut args2 = Map::new();
    args2.insert(
        "_headers".into(),
        json!({ "X-Allow": "from-arg", "X-Tool-Win": "from-arg-attempt" }),
    );
    let res2 = exec_enabled
        .execute_rest_tool(&srv, &tool, args2, req2)
        .await
        .unwrap();
    let text2 = match &res2.content[0] {
        mcp_core::protocol::ContentItem::Text { text } => text,
        _ => panic!("expected text"),
    };
    let hdrs2: Value = serde_json::from_str(text2).unwrap();
    assert_eq!(hdrs2["x-allow"], "from-arg");
    assert!(hdrs2.get("x-drop").is_none());
    assert_eq!(hdrs2["x-tool-win"], "from-tool");
}

#[tokio::test]
async fn unla_redis_wire_formats_redirect_307_and_prometheus_coverage() {
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;
    use mcp_core::oauth::{AuthorizationCode, OAuthClient, OAuthTokenRecord};
    use mcp_core::session::{
        PersistedSession, SessionBusAction, SessionBusMessage, decode_unla_session_stream_event,
        encode_unla_session_stream_event,
    };
    use mcp_template::context::RequestWrapper;
    use serde_json::Map;

    // 1. Unla Redis Session Meta & Stream Wire Format (`internal/mcp/session/redis.go`)
    let meta = PersistedSession {
        id: "sess-123".into(),
        created_at: "2026-12-06T12:00:00Z".into(),
        prefix: "/gateway/user".into(),
        session_type: "sse".into(),
        request_info: RequestWrapper::default(),
        extra: None,
    };
    let meta_json: Value = serde_json::to_value(&meta).unwrap();
    assert_eq!(meta_json["id"], "sess-123");
    assert_eq!(meta_json["created_at"], "2026-12-06T12:00:00Z");
    assert_eq!(meta_json["prefix"], "/gateway/user");
    assert_eq!(meta_json["type"], "sse");
    assert!(meta_json.get("request").is_some());

    let bus_msg = SessionBusMessage {
        origin_node: "node-a".into(),
        session_id: "sess-123".into(),
        action: SessionBusAction::Event {
            event: "message".into(),
            data: r#"{"jsonrpc":"2.0","id":1}"#.into(),
        },
    };
    let encoded_msg = encode_unla_session_stream_event(&bus_msg);
    let raw_msg: Value = serde_json::from_str(&encoded_msg).unwrap();
    assert_eq!(raw_msg["action"], "event");
    assert_eq!(raw_msg["meta"]["id"], "sess-123");
    assert_eq!(raw_msg["message"]["Event"], "message");
    // Data must be base64-encoded (Go `[]byte` JSON encoding)
    assert_ne!(raw_msg["message"]["Data"], r#"{"jsonrpc":"2.0","id":1}"#);
    let decoded = decode_unla_session_stream_event(&encoded_msg).unwrap();
    assert_eq!(decoded.session_id, "sess-123");
    match decoded.action {
        SessionBusAction::Event { event, data } => {
            assert_eq!(event, "message");
            assert_eq!(data, r#"{"jsonrpc":"2.0","id":1}"#);
        }
        other => panic!("unexpected decoded action: {other:?}"),
    }

    // 2. Unla Redis OAuth2 Wire Format (`internal/auth/storage/store.go`)
    let go_client_json = r#"{"client_id":"cid1","client_secret":"csec","redirect_uris":["http://localhost/cb"],"grant_types":["authorization_code"],"response_types":["code"],"scope":"openid profile","token_endpoint_auth_method":"client_secret_basic","created_at":1733443200,"updated_at":1733443200}"#;
    let client_rec: OAuthClient = serde_json::from_str(go_client_json).unwrap();
    assert_eq!(client_rec.client_id, "cid1");
    assert_eq!(client_rec.created_at, 1733443200);

    let go_code_json = r#"{"code":"abc","client_id":"cid1","redirect_uri":"http://localhost/cb","scope":["openid","mcp"],"code_challenge":"ch","code_challenge_method":"S256","expires_at":1733446800,"created_at":1733443200}"#;
    let code_rec: AuthorizationCode = serde_json::from_str(go_code_json).unwrap();
    assert_eq!(code_rec.code, "abc");
    assert_eq!(code_rec.scope, vec!["openid", "mcp"]);

    let go_tok_json = r#"{"access_token":"tok1","token_type":"Bearer","refresh_token":"ref1","client_id":"cid1","scope":["openid"],"expires_at":1733450400,"created_at":1733443200}"#;
    let tok_rec: OAuthTokenRecord = serde_json::from_str(go_tok_json).unwrap();
    assert_eq!(tok_rec.access_token, "tok1");
    assert_eq!(tok_rec.token_type, "Bearer");
    assert_eq!(tok_rec.refresh_token, "ref1");
    assert_eq!(tok_rec.scope, vec!["openid"]);

    // 3. 307 Temporary Redirect preserves POST method & body under ACL mode
    let target_app = Router::new().route(
        "/final",
        post(|body: String| async move { Json(json!({ "received": body })) }),
    );
    let target_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_addr = target_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(target_listener, target_app).await;
    });

    let redir_url = format!("http://{target_addr}/final");
    let redir_app = Router::new().route(
        "/jump",
        post(move || {
            let loc = redir_url.clone();
            async move {
                let mut h = HeaderMap::new();
                h.insert("location", loc.parse().unwrap());
                (StatusCode::TEMPORARY_REDIRECT, h)
            }
        }),
    );
    let redir_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redir_addr = redir_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(redir_listener, redir_app).await;
    });

    let exec_acl = HttpExecutor::new(InternalNetworkAcl {
        enabled: true,
        allowlist: vec!["127.0.0.1/32".into()],
    })
    .unwrap();
    let srv = mcp_config::mcp::ServerConfig {
        name: "redir-srv".into(),
        ..Default::default()
    };
    let tool = mcp_config::mcp::ToolConfig {
        name: "jump_tool".into(),
        method: "POST".into(),
        endpoint: format!("http://{redir_addr}/jump"),
        request_body: r#"{"hello":"307"}"#.into(),
        ..Default::default()
    };
    let res = exec_acl
        .execute_rest_tool(&srv, &tool, Map::new(), RequestWrapper::default())
        .await
        .unwrap();
    let txt = match &res.content[0] {
        mcp_core::protocol::ContentItem::Text { text } => text,
        _ => panic!("expected text"),
    };
    let parsed: Value = serde_json::from_str(txt).unwrap();
    assert_eq!(parsed["received"], r#"{"hello":"307"}"#);

    // 4. Prometheus `http_requests_total` captures 404 outcomes across all `dispatch_mcp` paths
    let hot = HotState::new(StateSnapshot::build(&[]));
    let state = GatewayAppState::new(hot, HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap());
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(gw_listener, gateway_router(state)).await;
    });
    let client = reqwest::Client::new();
    let miss = client
        .get(format!("http://{gw_addr}/does/not/exist"))
        .send()
        .await
        .unwrap();
    assert_eq!(miss.status(), 404);
    let metrics_text = client
        .get(format!("http://{gw_addr}/metrics"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        metrics_text.contains(r#"status="404""#),
        "expected 404 recorded in http_requests_total, got:\n{metrics_text}"
    );
}

#[tokio::test]
async fn tenant_jwt_hs_algorithms_isolation_overrides_and_downstream_forwarding() {
    use aws_lc_rs::hmac;
    use axum::http::HeaderMap;
    use axum::routing::{get, post};
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use mcp_config::mcp::{AuthConfig, MCPServerConfig, RouterConfig, ServerConfig, ToolConfig};
    use mcp_core::jwt::verify_tenant_jwt;
    use mcp_store::tenant_auth::TenantAuthState;
    use std::collections::{BTreeMap, HashMap};

    fn sign_jwt(alg: &str, claims: &Value, secret: &[u8]) -> String {
        let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"{alg}","typ":"JWT"}}"#));
        let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let signing_input = format!("{header}.{payload}");
        let hmac_alg = match alg {
            "HS256" => hmac::HMAC_SHA256,
            "HS384" => hmac::HMAC_SHA384,
            "HS512" => hmac::HMAC_SHA512,
            _ => hmac::HMAC_SHA256,
        };
        let key = hmac::Key::new(hmac_alg, secret);
        let sig = URL_SAFE_NO_PAD.encode(hmac::sign(&key, signing_input.as_bytes()).as_ref());
        format!("{signing_input}.{sig}")
    }

    let now = chrono::Utc::now().timestamp();
    let sec_a = b"tenant-a-super-secret-key-32-bytes!";
    let sec_b = b"tenant-b-other-secret-key-32-bytes!";

    // 1. Unit checks for HS256 / HS384 / HS512 + rejections
    for alg in ["HS256", "HS384", "HS512"] {
        let tok = sign_jwt(alg, &json!({ "user_id": "u1", "exp": now + 300 }), sec_a);
        let claims = verify_tenant_jwt(&tok, sec_a).unwrap();
        assert_eq!(claims["user_id"], "u1");
    }
    // Reject alg=none, RS256, wrong secret, expired, future nbf
    assert!(verify_tenant_jwt(&sign_jwt("none", &json!({"user_id":"u1"}), sec_a), sec_a).is_err());
    assert!(verify_tenant_jwt(&sign_jwt("RS256", &json!({"user_id":"u1"}), sec_a), sec_a).is_err());
    assert!(verify_tenant_jwt(&sign_jwt("HS256", &json!({"user_id":"u1"}), sec_a), sec_b).is_err());
    assert!(verify_tenant_jwt(&sign_jwt("HS256", &json!({"exp": now - 10}), sec_a), sec_a).is_err());
    assert!(verify_tenant_jwt(&sign_jwt("HS256", &json!({"nbf": now + 600}), sec_a), sec_a).is_err());

    // 2. Downstream REST echo + upstream Streamable HTTP MCP echo capturing headers
    let echo_app = Router::new()
        .route(
            "/rest",
            get(|headers: HeaderMap| async move {
                let map: serde_json::Map<String, Value> = headers
                    .iter()
                    .filter_map(|(k, v)| {
                        Some((
                            k.as_str().to_string(),
                            Value::String(v.to_str().ok()?.to_string()),
                        ))
                    })
                    .collect();
                Json(Value::Object(map))
            }),
        )
        .route(
            "/upstream-mcp",
            post(|headers: HeaderMap, Json(rpc): Json<Value>| async move {
                let method = rpc["method"].as_str().unwrap_or("");
                let id = rpc.get("id").cloned().unwrap_or(Value::Null);
                if method == "initialize" {
                    return Json(json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2024-11-05",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "name": "up", "version": "1.0" }
                        }
                    }));
                }
                if method == "notifications/initialized" {
                    return Json(json!({ "jsonrpc": "2.0", "result": {} }));
                }
                let hdrs: serde_json::Map<String, Value> = headers
                    .iter()
                    .filter_map(|(k, v)| {
                        Some((
                            k.as_str().to_string(),
                            Value::String(v.to_str().ok()?.to_string()),
                        ))
                    })
                    .collect();
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": serde_json::to_string(&hdrs).unwrap() }],
                        "isError": false
                    }
                }))
            }),
        );
    let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(up_listener, echo_app).await;
    });

    // Build configs for:
    // - tenant-a (has secret): default route (auto JWT), public route (auth.mode: none),
    //   upstream HTTP MCP proxy (mcpServers[].headers), upstream STDIO MCP (mcpServers[].env)
    // - tenant-b (has different secret): default route (auto JWT)
    // - tenant-c (no secret): explicit `auth.mode: jwt` (must fail-closed 401)
    let mut tool_headers = BTreeMap::new();
    tool_headers.insert("X-User-Id".into(), "{{ .Request.Claims.user_id }}".into());
    tool_headers.insert("X-Org-Id".into(), "{{ .Request.Claims.org.id }}".into());
    tool_headers.insert(
        "X-Scopes".into(),
        r#"{{ .Request.Claims.scopes | join "," }}"#.into(),
    );
    tool_headers.insert("X-Optional".into(), "{{ .Request.Claims.not_present }}".into());

    let mut proxy_headers = BTreeMap::new();
    proxy_headers.insert("X-Mcp-User".into(), "{{ .Request.Claims.user_id }}".into());
    proxy_headers.insert("X-Mcp-Org".into(), "{{ .Request.Claims.org.id }}".into());
    proxy_headers.insert("X-Mcp-Empty".into(), "{{ .Request.Claims.absent }}".into());

    let py_stdio = r#"import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line: continue
    req = json.loads(line)
    m = req.get("method")
    if m == "initialize":
        resp = {"jsonrpc":"2.0","id":req.get("id"),"result":{"protocolVersion":"2024-11-05","capabilities":{"tools":{}},"serverInfo":{"name":"py","version":"1.0"}}}
    elif m == "notifications/initialized":
        continue
    else:
        resp = {"jsonrpc":"2.0","id":req.get("id"),"result":{"content":[{"type":"text","text":json.dumps({"uid":os.environ.get("JWT_UID",""),"org":os.environ.get("JWT_ORG","")})}],"isError":False}}
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;
    let mut stdio_env = BTreeMap::new();
    stdio_env.insert("JWT_UID".into(), "{{ .Request.Claims.user_id }}".into());
    stdio_env.insert("JWT_ORG".into(), "{{ .Request.Claims.org.id }}".into());

    let cfg_a = MCPConfig {
        name: "svc-a".into(),
        tenant: "tenant-a".into(),
        routers: vec![
            RouterConfig {
                server: "rest-a".into(),
                prefix: "/ta/rest".into(),
                sse_prefix: None,
                cors: None,
                auth: Some(AuthConfig {
                    mode: "jwt".into(),
                    ..Default::default()
                }),
            },
            RouterConfig {
                server: "rest-a".into(),
                prefix: "/ta/noauth".into(),
                sse_prefix: None,
                cors: None,
                auth: None, // no auth enabled on router, even though tenant-a has a JWT secret
            },
            RouterConfig {
                server: "rest-a".into(),
                prefix: "/ta/public".into(),
                sse_prefix: None,
                cors: None,
                auth: Some(AuthConfig {
                    mode: "none".into(),
                    ..Default::default()
                }), // explicitly public
            },
            RouterConfig {
                server: "http-proxy-a".into(),
                prefix: "/ta/proxy".into(),
                sse_prefix: None,
                cors: None,
                auth: Some(AuthConfig {
                    mode: "jwt".into(),
                    ..Default::default()
                }),
            },
            RouterConfig {
                server: "stdio-a".into(),
                prefix: "/ta/stdio".into(),
                sse_prefix: None,
                cors: None,
                auth: Some(AuthConfig {
                    mode: "jwt".into(),
                    ..Default::default()
                }),
            },
        ],
        servers: vec![ServerConfig {
            name: "rest-a".into(),
            description: String::new(),
            version: String::new(),
            allowed_tools: vec!["echo_hdrs".into()],
            config: BTreeMap::new(),
            ..Default::default()
        }],
        tools: vec![ToolConfig {
            name: "echo_hdrs".into(),
            method: "GET".into(),
            endpoint: format!("http://{up_addr}/rest"),
            headers: tool_headers,
            ..Default::default()
        }],
        mcp_servers: vec![
            MCPServerConfig {
                server_type: "streamable-http".into(),
                name: "http-proxy-a".into(),
                url: Some(format!("http://{up_addr}/upstream-mcp")),
                headers: proxy_headers,
                ..Default::default()
            },
            MCPServerConfig {
                server_type: "stdio".into(),
                name: "stdio-a".into(),
                command: Some("python3".into()),
                args: vec!["-c".into(), py_stdio.into()],
                env: stdio_env,
                policy: "onDemand".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let cfg_b = MCPConfig {
        name: "svc-b".into(),
        tenant: "tenant-b".into(),
        routers: vec![RouterConfig {
            server: "rest-b".into(),
            prefix: "/tb/rest".into(),
            sse_prefix: None,
            cors: None,
            auth: Some(AuthConfig {
                mode: "jwt".into(),
                ..Default::default()
            }),
        }],
        servers: vec![ServerConfig {
            name: "rest-b".into(),
            description: String::new(),
            version: String::new(),
            allowed_tools: vec!["ping_b".into()],
            config: BTreeMap::new(),
            ..Default::default()
        }],
        tools: vec![ToolConfig {
            name: "ping_b".into(),
            method: "GET".into(),
            endpoint: format!("http://{up_addr}/rest"),
            ..Default::default()
        }],
        ..Default::default()
    };

    let cfg_c = MCPConfig {
        name: "svc-c".into(),
        tenant: "tenant-c".into(),
        routers: vec![RouterConfig {
            server: "rest-c".into(),
            prefix: "/tc/strict".into(),
            sse_prefix: None,
            cors: None,
            auth: Some(AuthConfig {
                mode: "jwt".into(),
                ..Default::default()
            }), // tenant-c has NO secret -> 401
        }],
        servers: vec![ServerConfig {
            name: "rest-c".into(),
            description: String::new(),
            version: String::new(),
            allowed_tools: vec!["ping_c".into()],
            config: BTreeMap::new(),
            ..Default::default()
        }],
        tools: vec![ToolConfig {
            name: "ping_c".into(),
            method: "GET".into(),
            endpoint: format!("http://{up_addr}/rest"),
            ..Default::default()
        }],
        ..Default::default()
    };

    let mut secrets = HashMap::new();
    secrets.insert("tenant-a".into(), String::from_utf8_lossy(sec_a).into_owned());
    secrets.insert("tenant-b".into(), String::from_utf8_lossy(sec_b).into_owned());
    let tenant_auth = TenantAuthState::new(secrets);

    let hot = HotState::new(StateSnapshot::build(&[cfg_a, cfg_b, cfg_c]));
    let gw_state = GatewayAppState::new(hot, HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap())
        .with_tenant_auth(tenant_auth);
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_addr = gw_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(gw_listener, gateway_router(gw_state)).await;
    });
    let base = format!("http://{gw_addr}");
    let client = reqwest::Client::new();

    let init_body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
    });
    let list_body = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    let call_body = json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "echo_hdrs", "arguments": {} }
    });

    // Discovery / listing (`initialize` + `tools/list`) succeed WITHOUT JWT even on JWT-protected routes
    let r_init_anon = client
        .post(format!("{base}/ta/rest/mcp"))
        .json(&init_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_init_anon.status(), 200);
    let anon_sid = r_init_anon
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let r_list_anon = client
        .post(format!("{base}/ta/rest/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &anon_sid)
        .json(&list_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_list_anon.status(), 200);
    assert!(r_list_anon.text().await.unwrap().contains("echo_hdrs"));

    // Invocation (`tools/call`) WITHOUT token on tenant-a auto-JWT route -> 401
    let r_no_tok = client
        .post(format!("{base}/ta/rest/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &anon_sid)
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_no_tok.status(), 401);

    // Tenant-c explicit auth.mode: jwt without tenant secret -> `tools/call` fails closed with 401
    let tok_a = sign_jwt(
        "HS384",
        &json!({ "user_id": "alice-99", "org": { "id": "org-42" }, "scopes": ["read", "mcp"], "exp": now + 300 }),
        sec_a,
    );
    let r_c_init = client
        .post(format!("{base}/tc/strict/mcp"))
        .json(&init_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_c_init.status(), 200);
    let sid_c = r_c_init
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let r_c = client
        .post(format!("{base}/tc/strict/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &sid_c)
        .header("authorization", format!("Bearer {tok_a}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "ping_c", "arguments": {} } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_c.status(), 401);

    // Tenant-a token rejected on tenant-b `tools/call` (cross-tenant cryptographic isolation)
    let r_b_init = client
        .post(format!("{base}/tb/rest/mcp"))
        .json(&init_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_b_init.status(), 200);
    let sid_b = r_b_init
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let r_cross = client
        .post(format!("{base}/tb/rest/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &sid_b)
        .header("authorization", format!("Bearer {tok_a}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "ping_b", "arguments": {} } }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_cross.status(), 401);

    // auth: None does NOT enforce JWT even when tenant-a has a JWT secret configured
    let r_noauth_init = client
        .post(format!("{base}/ta/noauth/mcp"))
        .json(&init_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_noauth_init.status(), 200);
    let sid_noauth = r_noauth_init
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let r_noauth_call = client
        .post(format!("{base}/ta/noauth/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &sid_noauth)
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_noauth_call.status(), 200);

    // auth.mode: none bypasses tenant-a JWT requirement even for `tools/call`
    let r_pub_init = client
        .post(format!("{base}/ta/public/mcp"))
        .json(&init_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_pub_init.status(), 200);
    let sid_pub = r_pub_init
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    let r_pub_call = client
        .post(format!("{base}/ta/public/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("mcp-session-id", &sid_pub)
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r_pub_call.status(), 200);

    // Helper to call Streamable HTTP tools/call with optional forged headers
    async fn call_tool(
        client: &reqwest::Client,
        url: &str,
        token: &str,
        tool_name: &str,
        forged: &[(&str, &str)],
    ) -> Value {
        let init = client
            .post(url)
            .header("authorization", format!("Bearer {token}"))
            .json(&json!({
                "jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(init.status(), 200);
        let sid = init
            .headers()
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        let mut req = client
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("authorization", format!("Bearer {token}"))
            .header("mcp-session-id", &sid);
        for (k, v) in forged {
            req = req.header(*k, *v);
        }
        let resp = req
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": tool_name, "arguments": {} }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let raw = resp.text().await.unwrap();
        let line = raw
            .lines()
            .find_map(|l| l.strip_prefix("data: ").or_else(|| l.strip_prefix("data:")))
            .unwrap_or(raw.trim());
        let rpc: Value = serde_json::from_str(line).unwrap();
        serde_json::from_str(rpc["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    // 3. REST tool receives verified Claims headers & strips/overwrites client-forged headers
    let rest_hdrs = call_tool(
        &client,
        &format!("{base}/ta/rest/mcp"),
        &tok_a,
        "echo_hdrs",
        &[("X-User-Id", "evil-spoof"), ("X-Optional", "evil-optional")],
    )
    .await;
    assert_eq!(rest_hdrs["x-user-id"], "alice-99");
    assert_eq!(rest_hdrs["x-org-id"], "org-42");
    assert_eq!(rest_hdrs["x-scopes"], "read,mcp");
    assert!(
        rest_hdrs.get("x-optional").is_none(),
        "forged header whose claim rendered empty must be stripped, got: {rest_hdrs}"
    );

    // 4. Upstream Streamable HTTP MCP proxy renders `mcpServers[].headers` from Claims & blocks spoofing
    let proxy_hdrs = call_tool(
        &client,
        &format!("{base}/ta/proxy/mcp"),
        &tok_a,
        "any_tool",
        &[("X-Mcp-User", "spoofed"), ("X-Mcp-Empty", "spoofed-empty")],
    )
    .await;
    assert_eq!(proxy_hdrs["x-mcp-user"], "alice-99");
    assert_eq!(proxy_hdrs["x-mcp-org"], "org-42");
    assert!(proxy_hdrs.get("x-mcp-empty").is_none());

    // 5. Upstream STDIO MCP server receives Claims via `mcpServers[].env` with per-request isolation
    let stdio_out = call_tool(&client, &format!("{base}/ta/stdio/mcp"), &tok_a, "any_tool", &[]).await;
    assert_eq!(stdio_out["uid"], "alice-99");
    assert_eq!(stdio_out["org"], "org-42");

    // 6. Legacy SSE: anonymous `/sse` allows `tools/list` without JWT, rejects unauthenticated `tools/call` (401),
    //    and accepts per-call Bearer JWT on `/message`; `/sse?token=...` authenticates session for subsequent `tools/call`.
    let sse_anon = client.get(format!("{base}/ta/rest/sse")).send().await.unwrap();
    assert_eq!(sse_anon.status(), 200);
    let sse_anon_sid = sse_anon
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    drop(sse_anon);

    let msg_list_anon = client
        .post(format!("{base}/ta/rest/message?sessionId={sse_anon_sid}"))
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .unwrap();
    assert_eq!(msg_list_anon.status(), 202);

    let msg_call_anon = client
        .post(format!("{base}/ta/rest/message?sessionId={sse_anon_sid}"))
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(msg_call_anon.status(), 401);

    let msg_call_with_tok = client
        .post(format!("{base}/ta/rest/message?sessionId={sse_anon_sid}"))
        .header("authorization", format!("Bearer {tok_a}"))
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(msg_call_with_tok.status(), 202);

    let sse_resp = client
        .get(format!("{base}/ta/rest/sse?token={tok_a}"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let sse_sid = sse_resp
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    drop(sse_resp);

    // Unauthenticated `/message` `tools/call` with verified SSE session succeeds (202 Accepted)
    let msg_ok = client
        .post(format!("{base}/ta/rest/message?sessionId={sse_sid}"))
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(msg_ok.status(), 202);

    // Unauthenticated `/message` `tools/call` with bogus sessionId fails 401
    let msg_bad = client
        .post(format!("{base}/ta/rest/message?sessionId=nonexistent"))
        .json(&call_body)
        .send()
        .await
        .unwrap();
    assert_eq!(msg_bad.status(), 401);
}
