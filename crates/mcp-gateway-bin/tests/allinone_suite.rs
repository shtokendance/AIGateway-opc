use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use mcp_gateway_bin::mock_server::mock_server_router;
use mcp_gateway_bin::telemetry::{JsonEventFormatter, RotatingFileWriter};
use mcp_gateway_bin::{RunMode, ServerOptions, build_app};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;

#[tokio::test]
async fn allinone_serves_apiserver_gateway_oauth_and_spa() {
    let web_dir = std::env::temp_dir().join(format!("bl_mcp_web_test_{}", std::process::id()));
    let _ = tokio::fs::remove_dir_all(&web_dir).await;
    tokio::fs::create_dir_all(&web_dir).await.unwrap();
    tokio::fs::write(
        web_dir.join("index.html"),
        "<!doctype html><html><body>Unla UI</body></html>",
    )
    .await
    .unwrap();

    let opts = ServerOptions {
        mode: RunMode::AllInOne,
        host: "127.0.0.1".into(),
        port: 0,
        config_dir: None,
        web_dir: Some(web_dir.clone()),
        admin_user: "admin".into(),
        admin_pass: "pass123".into(),
        jwt_secret: "test-jwt-secret-key-32-bytes-long".into(),
        issuer: "http://127.0.0.1".into(),
        enable_acl: false,
        ..Default::default()
    };

    let (app, _hot) = build_app(&opts).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
        let _ = tcp.set_nodelay(true);
    });
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // 1. Static SPA fallback (/ and /login, GET and HEAD)
    let html = client
        .get(format!("{base}/login"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(html.contains("Unla UI"));
    let head_res = client.head(format!("{base}/login")).send().await.unwrap();
    assert_eq!(head_res.status(), 200);

    // 2. Health probe
    let health: Value = client
        .get(format!("{base}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["status"], "ok");

    // 3. Login via apiserver -> upload YAML -> call MCP data plane immediately
    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"pass123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().unwrap();

    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let create_res = client
        .post(format!("{base}/api/mcp/configs"))
        .bearer_auth(token)
        .header("content-type", "application/yaml")
        .body(yaml)
        .send()
        .await
        .unwrap();
    assert_eq!(create_res.status(), 201);

    let init_res = client
        .post(format!("{base}/gateway/user/mcp"))
        .json(&json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(init_res.status(), 200);
    let sid = init_res
        .headers()
        .get("Mcp-Session-Id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let tools_sse = client
        .post(format!("{base}/gateway/user/mcp"))
        .header("Mcp-Session-Id", &sid)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let payload = tools_sse
        .lines()
        .find_map(|l| l.strip_prefix("data:"))
        .expect("expected SSE data line");
    let tools_resp: Value = serde_json::from_str(payload.trim()).unwrap();
    assert!(tools_resp["result"]["tools"].as_array().unwrap().len() >= 3);

    let _ = tokio::fs::remove_dir_all(&web_dir).await;
}

#[derive(Clone, Default)]
struct BufWriter(Arc<Mutex<Vec<u8>>>);

impl Write for BufWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for BufWriter {
    type Writer = BufWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[test]
fn telemetry_json_formatter_and_rotating_file_writer() {
    // 1. Verify JsonEventFormatter emits strict Unla zap-like JSON lines
    let buf = BufWriter::default();
    let sub = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(buf.clone())
            .event_format(JsonEventFormatter::default()),
    );
    tracing::subscriber::with_default(sub, || {
        tracing::info!(req_id = 42u64, ok = true, "gateway ready");
    });

    let raw = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    let line = raw.lines().next().expect("expected one JSON log line");
    let parsed: Value = serde_json::from_str(line).expect("must be valid JSON");
    assert!(parsed["time"].as_str().is_some_and(|s| s.contains('T')));
    assert_eq!(parsed["level"], "info");
    assert!(parsed["logger"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(parsed["msg"], "gateway ready");
    assert_eq!(parsed["req_id"], 42);
    assert_eq!(parsed["ok"], true);

    // 2. Verify RotatingFileWriter rotates on max_bytes and caps backups at max_backups
    let dir = std::env::temp_dir().join(format!("bl_mcp_rot_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let log_path = dir.join("gateway.log");

    let mut writer = RotatingFileWriter::open(&log_path, 32, 2).unwrap();
    for i in 0..5 {
        writeln!(writer, "log-entry-number-{i:04}-padding").unwrap();
    }
    writer.flush().unwrap();

    assert!(log_path.exists());
    assert!(dir.join("gateway.log.1").exists());
    assert!(dir.join("gateway.log.2").exists());
    assert!(!dir.join("gateway.log.3").exists());

    let latest = std::fs::read_to_string(&log_path).unwrap();
    assert!(latest.contains("log-entry-number-0004"));

    // 3. Verify gzip-compressed rotation (`compress: true`)
    let gz_path = dir.join("compressed.log");
    let mut gz_writer = RotatingFileWriter::open_with_options(&gz_path, 32, 2, 7, true).unwrap();
    for i in 0..4 {
        writeln!(gz_writer, "compressed-entry-{i:04}-padding").unwrap();
    }
    gz_writer.flush().unwrap();
    assert!(dir.join("compressed.log.1.gz").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mock_server_router_supports_full_user_lifecycle() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_server_router()).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // Missing user returns 404
    let miss = client
        .get(format!("{base}/users/email/nobody@example.com"))
        .send()
        .await
        .unwrap();
    assert_eq!(miss.status(), 404);

    // Create user -> 201
    let created = client
        .post(format!("{base}/users"))
        .json(&json!({ "username": "alice", "email": "alice@example.com" }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let user: Value = created.json().await.unwrap();
    assert_eq!(user["username"], "alice");
    assert!(!user["id"].as_str().unwrap().is_empty());

    // Fetch user -> 200
    let fetched: Value = client
        .get(format!("{base}/users/email/alice@example.com"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["email"], "alice@example.com");

    // Update preferences -> 200
    let updated: Value = client
        .put(format!("{base}/users/alice@example.com/preferences"))
        .json(&json!({
            "isPublic": true,
            "showEmail": false,
            "theme": "dark",
            "tags": ["rust", "mcp"],
            "settings": { "lang": "zh" },
            "notifications": [{ "type": "email", "channel": "inbox", "enabled": true, "frequency": 1.0 }]
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated["preferences"]["theme"], "dark");
    assert_eq!(updated["preferences"]["isPublic"], true);

    // Update avatar via multipart/form-data -> 200
    let boundary = "----bl-mcp-boundary";
    let multipart_body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"url\"\r\n\r\nhttps://cdn.example.com/a.png\r\n--{boundary}--\r\n"
    );
    let avatar_res = client
        .post(format!("{base}/users/alice@example.com/avatar"))
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(multipart_body)
        .send()
        .await
        .unwrap();
    assert_eq!(avatar_res.status(), 200);
    let avatar: Value = avatar_res.json().await.unwrap();
    assert_eq!(avatar["avatarUrl"], "https://cdn.example.com/a.png");
}

#[tokio::test]
async fn logger_timezone_go_format_traceparent_conditional_oauth_and_web_prefix() {
    use chrono::TimeZone;
    use mcp_config::app::GatewayAppConfig;
    use mcp_gateway_bin::telemetry::{LogTimezone, format_log_timestamp, go_time_format_to_chrono};
    use opentelemetry_sdk::propagation::TraceContextPropagator;

    // 1. Go `logger.time_format` & `logger.time_zone`
    let ts = chrono::Utc.with_ymd_and_hms(2026, 12, 6, 10, 20, 30).unwrap();
    let chrono_fmt = go_time_format_to_chrono("2006-01-02 15:04:05").unwrap();
    assert_eq!(
        format_log_timestamp(ts, LogTimezone::parse("+08:00"), Some(&chrono_fmt)),
        "2026-12-06 18:20:30"
    );
    assert_eq!(
        format_log_timestamp(ts, LogTimezone::parse("Asia/Shanghai"), Some(&chrono_fmt)),
        "2026-12-06 18:20:30"
    );

    // JsonEventFormatter emits formatted time + `trace_id` from enclosing span
    let buf = BufWriter::default();
    let sub = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(buf.clone())
            .event_format(JsonEventFormatter::new("+08:00", "2006-01-02 15:04:05")),
    );
    tracing::subscriber::with_default(sub, || {
        let span = tracing::info_span!("req", trace_id = "4bf92f3577b34da6a3ce929d0e0e4736");
        let _g = span.enter();
        tracing::info!("traced log event");
    });
    let raw = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    let parsed: Value = serde_json::from_str(raw.lines().next().unwrap()).unwrap();
    assert_eq!(parsed["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736");
    assert!(
        !parsed["time"].as_str().unwrap().contains('T'),
        "expected Go space-separated format, got {}",
        parsed["time"]
    );

    // 2. Reload interval normalization (`<= 1s` -> `600s` floor)
    let gw_fast = GatewayAppConfig::from_yaml_with_env("reload_interval: 500ms\n").unwrap();
    assert_eq!(gw_fast.normalized_reload_interval().as_secs(), 600);
    let gw_ok = GatewayAppConfig::from_yaml_with_env("reload_interval: 30s\n").unwrap();
    assert_eq!(gw_ok.normalized_reload_interval().as_secs(), 30);

    // 3. Conditional OAuth2 route mounting & `/web` static prefix + W3C `traceparent` propagation
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let web_dir = std::env::temp_dir().join(format!("bl_mcp_web_prefix_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&web_dir);
    std::fs::create_dir_all(web_dir.join("assets")).unwrap();
    std::fs::write(web_dir.join("index.html"), "<html>unla-web</html>").unwrap();
    std::fs::write(web_dir.join("assets/app.js"), "console.log('ok');").unwrap();

    // Backend echo server capturing outbound `traceparent`
    let echo_app = axum::Router::new().route(
        "/echo",
        axum::routing::get(|headers: axum::http::HeaderMap| async move {
            let tp = headers
                .get("traceparent")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            axum::Json(json!({ "traceparent": tp }))
        }),
    );
    let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_addr = echo_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(echo_listener, echo_app).await;
    });

    // Gateway config WITHOUT `auth.oauth2` -> OAuth2 routes must NOT be mounted
    let gw_cfg =
        GatewayAppConfig::from_yaml_with_env("tool_access:\n  internal_network:\n    enabled: false\n")
            .unwrap();
    let opts = ServerOptions {
        mode: RunMode::AllInOne,
        web_dir: Some(web_dir.clone()),
        gateway_cfg: Some(gw_cfg),
        ..Default::default()
    };
    let (app, hot) = build_app(&opts).await.unwrap();
    // Register a REST-to-MCP route targeting echo_addr
    let mcp_yaml = format!(
        r#"name: trace-demo
tenant: default
routers:
  - server: trace-demo
    prefix: /gateway/trace
servers:
  - name: trace-demo
    allowedTools: [ping_trace]
tools:
  - name: ping_trace
    description: test traceparent
    method: GET
    endpoint: http://{echo_addr}/echo
"#
    );
    let cfg = mcp_config::mcp::MCPConfig::from_yaml(&mcp_yaml).unwrap();
    hot.reload(&[cfg]);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // OAuth2 metadata route must NOT be mounted when `auth.oauth2` is None (falls through to SPA HTML, not OAuth JSON)
    let oauth_res = client
        .get(format!("{base}/.well-known/oauth-authorization-server"))
        .send()
        .await
        .unwrap();
    let ct = oauth_res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(
        !ct.contains("application/json"),
        "oauth2 endpoint should not be mounted when auth.oauth2 is omitted"
    );

    // `/web/assets/app.js` static mount compatibility
    let js_res = client
        .get(format!("{base}/web/assets/app.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(js_res.status(), 200);
    assert_eq!(js_res.text().await.unwrap(), "console.log('ok');");

    // Inbound `traceparent` propagates to downstream REST call!
    let init_res = client
        .post(format!("{base}/gateway/trace/mcp"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1.0" }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(init_res.status(), 200);
    let sid = init_res
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    let incoming_tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let call_res = client
        .post(format!("{base}/gateway/trace/mcp"))
        .header("accept", "application/json, text/event-stream")
        .header("traceparent", incoming_tp)
        .header("mcp-session-id", &sid)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "ping_trace", "arguments": {} }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(call_res.status(), 200);
    let raw_body = call_res.text().await.unwrap();
    let json_line = raw_body
        .lines()
        .find_map(|l| l.strip_prefix("data: ").or_else(|| l.strip_prefix("data:")))
        .unwrap_or(raw_body.trim());
    let call_json: Value = serde_json::from_str(json_line).unwrap();
    let inner_text = call_json["result"]["content"][0]["text"].as_str().unwrap();
    let echo_json: Value = serde_json::from_str(inner_text).unwrap();
    assert!(
        echo_json["traceparent"]
            .as_str()
            .unwrap()
            .contains("4bf92f3577b34da6a3ce929d0e0e4736"),
        "expected outbound traceparent to carry inbound trace id, got: {echo_json}"
    );

    let _ = std::fs::remove_dir_all(&web_dir);
}

#[tokio::test]
async fn allinone_tenant_jwt_management_masking_hot_rotation_and_db_migration() {
    use aws_lc_rs::hmac;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use mcp_config::app::{ApiServerAppConfig, DatabaseConfig, GatewayAppConfig};

    fn sign_hs256(claims: &Value, secret: &[u8]) -> String {
        let h = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let p = URL_SAFE_NO_PAD.encode(serde_json::to_vec(claims).unwrap());
        let input = format!("{h}.{p}");
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
        let sig = URL_SAFE_NO_PAD.encode(hmac::sign(&key, input.as_bytes()).as_ref());
        format!("{input}.{sig}")
    }

    let tmp_db = std::env::temp_dir().join(format!("bl_mcp_tenant_jwt_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_db);
    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: tmp_db.to_string_lossy().into_owned(),
        ..Default::default()
    };

    let api_cfg = ApiServerAppConfig {
        database: db_cfg.clone(),
        storage: mcp_config::app::StorageConfig {
            storage_type: "db".into(),
            database: db_cfg.clone(),
            ..Default::default()
        },
        ..Default::default()
    };

    let gw_cfg = GatewayAppConfig {
        storage: mcp_config::app::StorageConfig {
            storage_type: "db".into(),
            database: db_cfg.clone(),
            ..Default::default()
        },
        tool_access: mcp_config::app::ToolAccessConfig {
            internal_network: mcp_config::app::InternalNetworkAccessConfig {
                enabled: Some(false),
                ..Default::default()
            },
        },
        ..Default::default()
    };

    let opts = ServerOptions {
        mode: RunMode::AllInOne,
        gateway_cfg: Some(gw_cfg),
        apiserver_cfg: Some(api_cfg),
        ..Default::default()
    };
    let (app, _hot) = build_app(&opts).await.unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // Login as admin
    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({ "username": "admin", "password": "admin" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let admin_jwt = login["token"].as_str().unwrap();

    // 1. Create tenant `acme` with `jwtSecretKey` -> response masks plaintext and sets `hasJwtSecret: true`
    let sec1 = "acme-initial-secret-32-bytes-key!";
    let create_t: Value = client
        .post(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_jwt)
        .json(&json!({
            "name": "acme",
            "prefix": "/acme",
            "description": "Acme Corp",
            "jwtSecretKey": sec1
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(create_t["data"]["hasJwtSecret"], true);
    assert_eq!(
        create_t["data"]["jwtSecretKey"], sec1,
        "admin must see configured jwtSecretKey in tenant API response"
    );

    // Verify admin sees `jwtSecretKey` in list/get while a normal user in the same tenant does NOT
    let list_admin: Value = client
        .get(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let acme_admin = list_admin["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "acme")
        .unwrap();
    assert_eq!(acme_admin["jwtSecretKey"], sec1);

    let acme_id = create_t["data"]["id"].as_u64().unwrap();
    let create_u = client
        .post(format!("{base}/api/auth/users"))
        .bearer_auth(admin_jwt)
        .json(&json!({
            "username": "alice",
            "password": "password123",
            "role": "normal",
            "tenantIds": [acme_id]
        }))
        .send()
        .await
        .unwrap();
    assert!(create_u.status().is_success());
    let alice_login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({ "username": "alice", "password": "password123" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let alice_jwt = alice_login["token"].as_str().unwrap();
    let list_normal: Value = client
        .get(format!("{base}/api/auth/tenants"))
        .bearer_auth(alice_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let acme_normal = list_normal["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "acme")
        .unwrap();
    assert_eq!(acme_normal["hasJwtSecret"], true);
    assert!(
        acme_normal.get("jwtSecretKey").is_none(),
        "normal user must never see plaintext jwtSecretKey"
    );
    let get_normal: Value = client
        .get(format!("{base}/api/auth/tenants/acme"))
        .bearer_auth(alice_jwt)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(get_normal["data"].get("jwtSecretKey").is_none());

    // Create MCP config under `acme`
    let acme_yaml = r#"name: acme-svc
tenant: acme
routers:
  - server: acme-svc
    prefix: /acme/api
    auth:
      mode: jwt
servers:
  - name: acme-svc
    allowedTools: []
"#;
    let create_cfg = client
        .post(format!("{base}/api/mcp/configs"))
        .bearer_auth(admin_jwt)
        .header("content-type", "application/yaml")
        .body(acme_yaml)
        .send()
        .await
        .unwrap();
    assert_eq!(create_cfg.status(), 201);

    let init_req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }
    });
    let list_req = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} });
    let call_req = json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "nonexistent_tool", "arguments": {} }
    });
    let exp = chrono::Utc::now().timestamp() + 300;
    let tok1 = sign_hs256(&json!({ "user_id": "u1", "exp": exp }), sec1.as_bytes());

    // Discovery (`initialize` + `tools/list`) succeeds WITHOUT JWT
    let init_resp = client
        .post(format!("{base}/acme/api/mcp"))
        .json(&init_req)
        .send()
        .await
        .unwrap();
    assert_eq!(init_resp.status(), 200);
    let sid = init_resp
        .headers()
        .get("mcp-session-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .json(&list_req)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Invocation (`tools/call`): without token -> 401; with sec1 token -> passes JWT guard (not 401)
    assert_eq!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_ne!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .header("authorization", format!("Bearer {tok1}"))
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // 2. Updating description WITHOUT `jwtSecretKey` keeps existing secret intact
    let upd_keep: Value = client
        .put(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_jwt)
        .json(&json!({ "name": "acme", "description": "Acme Updated" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upd_keep["data"]["hasJwtSecret"], true);
    assert_eq!(upd_keep["data"]["jwtSecretKey"], sec1);
    assert_ne!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .header("authorization", format!("Bearer {tok1}"))
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // 3. Rotating `jwtSecretKey` immediately invalidates tok1 and accepts tok2 (hot reload)
    let sec2 = "acme-rotated-secret-32-bytes-key!";
    let tok2 = sign_hs256(&json!({ "user_id": "u1", "exp": exp }), sec2.as_bytes());
    let upd_rot: Value = client
        .put(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_jwt)
        .json(&json!({ "name": "acme", "jwtSecretKey": sec2 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upd_rot["data"]["hasJwtSecret"], true);
    assert_eq!(upd_rot["data"]["jwtSecretKey"], sec2);
    assert_eq!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .header("authorization", format!("Bearer {tok1}"))
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_ne!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .header("authorization", format!("Bearer {tok2}"))
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // 4. Clearing `jwtSecretKey: ""` on an explicit `mode: jwt` route fails closed (401);
    // switching the router to `mode: none` disables tenant-level JWT auth immediately.
    let upd_clear: Value = client
        .put(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_jwt)
        .json(&json!({ "name": "acme", "jwtSecretKey": "" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(upd_clear["data"]["hasJwtSecret"], false);
    assert_eq!(upd_clear["data"]["jwtSecretKey"], "");
    assert_eq!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    let public_yaml = acme_yaml.replace("mode: jwt", "mode: none");
    let upd_public = client
        .put(format!("{base}/api/mcp/configs"))
        .bearer_auth(admin_jwt)
        .header("content-type", "application/yaml")
        .body(public_yaml)
        .send()
        .await
        .unwrap();
    assert!(upd_public.status().is_success());
    assert_ne!(
        client
            .post(format!("{base}/acme/api/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid)
            .json(&call_req)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    let _ = std::fs::remove_file(&tmp_db);
}

#[test]
fn cli_migrate_status_and_up_work_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_bl-mcp-gateway");
    let pid = std::process::id();
    let tmp_db = std::env::temp_dir().join(format!("bl_mcp_cli_mig_{pid}.db"));
    let tmp_conf = std::env::temp_dir().join(format!("bl_mcp_cli_mig_{pid}.yaml"));
    let _ = std::fs::remove_file(&tmp_db);

    std::fs::write(
        &tmp_conf,
        format!(
            "storage:\n  type: db\n  database:\n    type: sqlite\n    dbname: \"{}\"\n",
            tmp_db.display()
        ),
    )
    .unwrap();

    // 1. status on fresh DB -> 0 applied, 3 pending
    let st1 = std::process::Command::new(bin)
        .args(["migrate", "status", "--conf"])
        .arg(&tmp_conf)
        .output()
        .unwrap();
    assert!(
        st1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&st1.stderr)
    );
    let out1 = String::from_utf8_lossy(&st1.stdout);
    assert!(out1.contains("[PENDING]"), "out1={out1}");
    assert!(out1.contains("Summary: 0 applied, 3 pending"), "out1={out1}");

    // 2. up -> applied=3, skipped=0
    let up1 = std::process::Command::new(bin)
        .args(["migrate", "up", "--conf"])
        .arg(&tmp_conf)
        .output()
        .unwrap();
    assert!(
        up1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&up1.stderr)
    );
    let out_up1 = String::from_utf8_lossy(&up1.stdout);
    assert!(out_up1.contains("applied=3, skipped=0"), "out_up1={out_up1}");

    // 3. status after up -> 3 applied, 0 pending
    let st2 = std::process::Command::new(bin)
        .args(["migrate", "status", "--conf"])
        .arg(&tmp_conf)
        .output()
        .unwrap();
    assert!(
        st2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&st2.stderr)
    );
    let out2 = String::from_utf8_lossy(&st2.stdout);
    assert!(out2.contains("[APPLIED]"), "out2={out2}");
    assert!(out2.contains("Summary: 3 applied, 0 pending"), "out2={out2}");

    // 4. up again -> idempotent: applied=0, skipped=3
    let up2 = std::process::Command::new(bin)
        .args(["migrate", "up", "--conf"])
        .arg(&tmp_conf)
        .output()
        .unwrap();
    assert!(
        up2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&up2.stderr)
    );
    let out_up2 = String::from_utf8_lossy(&up2.stdout);
    assert!(out_up2.contains("applied=0, skipped=3"), "out_up2={out_up2}");

    let _ = std::fs::remove_file(&tmp_db);
    let _ = std::fs::remove_file(&tmp_conf);
}
