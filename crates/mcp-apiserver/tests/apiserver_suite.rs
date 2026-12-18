use std::sync::Arc;

use mcp_apiserver::auth_store::AuthStore;
use mcp_apiserver::chat_store::ChatStore;
use mcp_apiserver::jwt::JwtService;
use mcp_apiserver::router::{ApiState, RuntimeWebConfig, apiserver_router};
use mcp_store::state::HotState;
use mcp_store::store::MemoryStore;
use serde_json::{Value, json};
use tokio::net::TcpListener;

async fn spawn_apiserver() -> (String, HotState) {
    let store = Arc::new(MemoryStore::new());
    let hot_state = HotState::default();
    let state = ApiState {
        store,
        hot_state: hot_state.clone(),
        tenant_auth: mcp_store::tenant_auth::TenantAuthState::default(),
        auth: AuthStore::with_admin("admin", "secret-pass"),
        jwt: JwtService::new(b"test-jwt-secret-key-32-bytes-long", 3600),
        chat: ChatStore::new(),
        runtime_cfg: RuntimeWebConfig::default(),
        capabilities: None,
        notifier: None,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, apiserver_router(state)).await;
    });
    (format!("http://{addr}"), hot_state)
}

#[tokio::test]
async fn apiserver_matches_unla_web_contract() {
    let (base, hot) = spawn_apiserver().await;
    let client = reqwest::Client::new();

    // 1. Public runtime-config & login
    let rc: Value = client
        .get(format!("{base}/api/runtime-config"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rc["apiBaseUrl"], "/api");

    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().unwrap();

    // 1b. /api/auth/user/info returns top-level role and TenantRecord array
    let info: Value = client
        .get(format!("{base}/api/auth/user/info"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(info["role"], "admin");
    assert_eq!(info["tenants"][0]["name"], "default");
    assert_eq!(info["tenants"][0]["prefix"], "/gateway");
    assert_eq!(info["tenants"][0]["id"], 1);
    assert!(info["createdAt"].as_str().is_some_and(|s| s.contains('T')));
    assert!(
        info["tenants"][0]["createdAt"]
            .as_str()
            .is_some_and(|s| s.contains('T'))
    );

    // 1c. /api/auth/users returns raw JSON array matching Unla (`auth.go:236`) and /api/auth/tenants returns createdAt/updatedAt
    let users_list: Value = client
        .get(format!("{base}/api/auth/users"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        users_list[0]["createdAt"]
            .as_str()
            .is_some_and(|s| s.contains('T'))
    );
    assert!(users_list[0].get("tenants").is_none());

    let tenants_list: Value = client
        .get(format!("{base}/api/auth/tenants"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        tenants_list["data"][0]["createdAt"]
            .as_str()
            .is_some_and(|s| s.contains('T'))
    );

    // 2. Create config with application/yaml (matching unla/web api.ts)
    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let create_resp = client
        .post(format!("{base}/api/mcp/configs"))
        .bearer_auth(token)
        .header("content-type", "application/yaml")
        .body(yaml)
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), 201);
    let create_body: Value = create_resp.json().await.unwrap();
    assert_eq!(create_body["status"], "success");
    assert!(create_body["message"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(hot.snapshot().match_prefix("/gateway/user/mcp").is_some());

    // Duplicate MCP config create returns 409 Conflict (`mcp.go:552-558`)
    let dup_cfg = client
        .post(format!("{base}/api/mcp/configs"))
        .bearer_auth(token)
        .header("content-type", "application/yaml")
        .body(yaml)
        .send()
        .await
        .unwrap();
    assert_eq!(dup_cfg.status(), 409);

    // Invalid non-numeric tenantId returns 400; missing tenantId returns 404 (`mcp.go:375-447`)
    assert_eq!(
        client
            .get(format!("{base}/api/mcp/configs?tenantId=abc"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        client
            .get(format!("{base}/api/mcp/configs?tenantId=99999"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // 3. Capabilities endpoint
    let caps: Value = client
        .get(format!("{base}/api/mcp/capabilities/default/mock-server"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(caps["data"]["tools"].as_array().unwrap().len() >= 3);
    assert_eq!(caps["data"]["tools"][0]["enabled"], true);
    assert!(
        caps["data"]["lastSynced"]
            .as_str()
            .is_some_and(|s| s.contains('T'))
    );

    // 4. OpenAPI import
    let openapi_json = r#"{
      "openapi": "3.0.0",
      "info": {"title": "Pet API"},
      "servers": [{"url": "https://api.example.com"}],
      "paths": {
        "/pets/{petId}": {
          "get": {
            "operationId": "get_pet",
            "parameters": [{"name":"petId","in":"path","required":true,"schema":{"type":"string"}}]
          }
        }
      }
    }"#;
    let imp: Value = client
        .post(format!(
            "{base}/api/openapi/import?name=pets&prefix=/gateway/pets"
        ))
        .bearer_auth(token)
        .body(openapi_json)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(imp["data"]["tools"][0]["name"], "get_pet");
    assert_eq!(
        imp["data"]["tools"][0]["endpoint"],
        "{{.Config.url}}/pets/{{.Args.petId}}"
    );
    assert_eq!(
        imp["data"]["servers"][0]["config"]["url"],
        "https://api.example.com"
    );

    // 5. Chat sessions & system prompt
    let msg: Value = client
        .post(format!("{base}/api/chat/messages"))
        .bearer_auth(token)
        .json(&json!({"content":"hello mcp"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = msg["data"]["session_id"].as_str().unwrap();

    let sessions: Value = client
        .get(format!("{base}/api/chat/sessions"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sessions["data"][0]["id"], sid);
}

#[tokio::test]
async fn auth_store_sqlite_bcrypt_and_i18n() {
    use mcp_config::app::DatabaseConfig;

    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: ":memory:".into(),
        ..Default::default()
    };
    let auth = AuthStore::connect(&db_cfg, "admin", "strong-pass").await.unwrap();
    let u = auth.authenticate("admin", "strong-pass").await.unwrap();
    assert!(u.password.starts_with("$2"));
    assert!(auth.authenticate("admin", "wrong-pass").await.is_none());

    let (base, _) = spawn_apiserver().await;
    let client = reqwest::Client::new();
    let err_zh: Value = client
        .post(format!("{base}/api/auth/login"))
        .header("Accept-Language", "zh-CN")
        .json(&json!({"username":"admin","password":"bad"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(err_zh["error"], "用户名或密码错误");
}

#[tokio::test]
async fn tenant_rbac_prefix_validation_and_deleted_version_restore() {
    let (base, _hot) = spawn_apiserver().await;
    let client = reqwest::Client::new();

    // Admin login
    let admin_login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let admin_tok = admin_login["token"].as_str().unwrap();

    // Create tenant "team-a" with prefix "/team-a"
    let t_resp = client
        .post(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_tok)
        .json(&json!({"name":"team-a","prefix":"/team-a","description":"Team A"}))
        .send()
        .await
        .unwrap();
    assert_eq!(t_resp.status(), 201);

    // Duplicate & parent/child overlapping tenant prefix rejected with 409 Conflict; root "/" rejected with 400
    let dup_prefix = client
        .post(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_tok)
        .json(&json!({"name":"team-b","prefix":"/team-a/"}))
        .send()
        .await
        .unwrap();
    assert_eq!(dup_prefix.status(), 409);

    let child_prefix = client
        .post(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_tok)
        .json(&json!({"name":"team-sub","prefix":"/team-a/sub"}))
        .send()
        .await
        .unwrap();
    assert_eq!(child_prefix.status(), 409);

    let root_prefix = client
        .post(format!("{base}/api/auth/tenants"))
        .bearer_auth(admin_tok)
        .json(&json!({"name":"team-root","prefix":"/"}))
        .send()
        .await
        .unwrap();
    assert_eq!(root_prefix.status(), 400);

    // Create normal user assigned only to "team-a"
    let u_resp = client
        .post(format!("{base}/api/auth/users"))
        .bearer_auth(admin_tok)
        .json(&json!({"username":"alice","password":"pw123","role":"normal","tenants":["team-a"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(u_resp.status(), 201);

    let alice_login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"alice","password":"pw123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let alice_tok = alice_login["token"].as_str().unwrap();

    // Normal user cannot create tenants or call /sync
    assert_eq!(
        client
            .post(format!("{base}/api/auth/tenants"))
            .bearer_auth(alice_tok)
            .json(&json!({"name":"rogue","prefix":"/rogue"}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/api/mcp/configs/sync"))
            .bearer_auth(alice_tok)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Normal user can read own profile, denied others
    assert_eq!(
        client
            .get(format!("{base}/api/auth/users/alice"))
            .bearer_auth(alice_tok)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(format!("{base}/api/auth/users/admin"))
            .bearer_auth(alice_tok)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Normal user sees only team-a in /api/auth/tenants
    let alice_tenants: Value = client
        .get(format!("{base}/api/auth/tenants"))
        .bearer_auth(alice_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alice_tenants["data"].as_array().unwrap().len(), 1);
    assert_eq!(alice_tenants["data"][0]["name"], "team-a");

    // Router prefix outside tenant prefix is rejected with 400
    let bad_prefix_yaml = r#"
name: bad-svc
tenant: team-a
routers:
  - server: bad-svc
    prefix: /other/svc
servers:
  - name: bad-svc
tools: []
"#;
    assert_eq!(
        client
            .post(format!("{base}/api/mcp/configs"))
            .bearer_auth(alice_tok)
            .header("content-type", "application/yaml")
            .body(bad_prefix_yaml)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    // Valid config inside /team-a/svc succeeds, records alice as created_by, can be deleted and restored
    let good_yaml = r#"
name: good-svc
tenant: team-a
routers:
  - server: good-svc
    prefix: /team-a/svc
servers:
  - name: good-svc
tools: []
"#;
    assert_eq!(
        client
            .post(format!("{base}/api/mcp/configs"))
            .bearer_auth(alice_tok)
            .header("content-type", "application/yaml")
            .body(good_yaml)
            .send()
            .await
            .unwrap()
            .status(),
        201
    );
    assert_eq!(
        client
            .delete(format!("{base}/api/mcp/configs/team-a/good-svc"))
            .bearer_auth(alice_tok)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // includeDeleted=true returns deleted config on BOTH /configs/names AND /configs
    let names_inc: Value = client
        .get(format!(
            "{base}/api/mcp/configs/names?tenant=team-a&includeDeleted=true"
        ))
        .bearer_auth(alice_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(names_inc["data"], json!(["good-svc"]));

    let cfgs_inc: Value = client
        .get(format!(
            "{base}/api/mcp/configs?tenant=team-a&includeDeleted=true"
        ))
        .bearer_auth(alice_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfgs_inc["data"].as_array().unwrap().len(), 1);
    assert_eq!(cfgs_inc["data"][0]["name"], "good-svc");

    // Versions include deleted config, record real actor ("alice"), encode sections as JSON strings,
    // leave all versions inactive after delete, and allow querying by ?names=good-svc without ?tenant=
    let vers: Value = client
        .get(format!("{base}/api/mcp/configs/versions?names=good-svc"))
        .bearer_auth(alice_tok)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(vers["data"].as_array().unwrap().len(), 2);
    assert_eq!(vers["data"][0]["created_by"], "alice");
    assert_eq!(vers["data"][0]["is_active"], false);
    assert_eq!(vers["data"][1]["is_active"], false);
    let routers_json: Value = serde_json::from_str(vers["data"][0]["routers"].as_str().unwrap())
        .expect("routers must be valid JSON string");
    assert_eq!(routers_json[0]["prefix"], "/team-a/svc");
    assert_eq!(vers["data"][0]["hash"].as_str().unwrap().len(), 64);

    // Disabled user login returns 403 (`auth.go:62-69`)
    assert_eq!(
        client
            .put(format!("{base}/api/auth/users"))
            .bearer_auth(admin_tok)
            .json(&json!({"username":"alice","isActive":false}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .post(format!("{base}/api/auth/login"))
            .json(&json!({"username":"alice","password":"pw123"}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .put(format!("{base}/api/auth/users"))
            .bearer_auth(admin_tok)
            .json(&json!({"username":"alice","isActive":true}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );

    // Restore version 1 brings it back into active configs
    assert_eq!(
        client
            .post(format!(
                "{base}/api/mcp/configs/team-a/good-svc/versions/1/active"
            ))
            .bearer_auth(alice_tok)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn openapi_allof_formdata_31_and_sqlite_chat_persistence() {
    use mcp_apiserver::openapi::import_openapi_spec;
    use mcp_config::app::DatabaseConfig;

    let spec = r##"{
      "openapi": "3.1.0",
      "info": {"title": "Orders API"},
      "servers": [{"url": "https://orders.example.com"}],
      "components": {
        "schemas": {
          "BaseOrder": {
            "type": "object",
            "required": ["orderId"],
            "properties": {
              "orderId": {"type": ["string", "null"], "description": "Order ID"}
            }
          },
          "CreateOrder": {
            "allOf": [
              {"$ref": "#/components/schemas/BaseOrder"},
              {
                "type": "object",
                "properties": {
                  "note": {"type": "string", "description": "Optional note"}
                }
              }
            ]
          }
        }
      },
      "paths": {
        "/orders/{id}": {
          "post": {
            "summary": "Create order",
            "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}],
            "requestBody": {
              "required": true,
              "content": {
                "application/json": {
                  "schema": {"$ref": "#/components/schemas/CreateOrder"}
                }
              }
            }
          }
        },
        "/upload": {
          "post": {
            "operationId": "upload_doc",
            "requestBody": {
              "content": {
                "multipart/form-data": {
                  "schema": {
                    "type": "object",
                    "properties": {
                      "title": {"type": "string"}
                    }
                  }
                }
              }
            }
          }
        }
      }
    }"##;

    let cfg = import_openapi_spec(spec, "orders", "default", "/gateway/orders").unwrap();
    let create_tool = cfg.tools.iter().find(|t| t.name == "post_orders_argid").unwrap();
    assert_eq!(create_tool.args[0].name, "id");
    assert_eq!(create_tool.args[0].position, "path");
    assert!(
        create_tool
            .args
            .iter()
            .any(|a| a.name == "orderId" && a.arg_type == "string")
    );
    assert!(
        create_tool
            .args
            .iter()
            .any(|a| a.name == "note" && a.position == "body")
    );

    let upload_tool = cfg.tools.iter().find(|t| t.name == "upload_doc").unwrap();
    assert_eq!(upload_tool.args[0].name, "title");
    assert_eq!(upload_tool.args[0].position, "form-data");

    // Verify SQLite-backed ChatStore persists across reconnect
    let tmp_db = std::env::temp_dir().join(format!("bl_mcp_chat_test_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_db);
    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: tmp_db.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let chat1 = ChatStore::connect(&db_cfg).await.unwrap();
    chat1.set_system_prompt("You are MCP assistant".into()).await;
    let m = chat1
        .append_message(None, "user".into(), "persisted hello".into())
        .await;
    let sid = m.session_id.clone();
    drop(chat1);

    let chat2 = ChatStore::connect(&db_cfg).await.unwrap();
    assert_eq!(chat2.get_system_prompt().await, "You are MCP assistant");
    let msgs = chat2.get_messages(&sid).await;
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].content, "persisted hello");
    let _ = std::fs::remove_file(&tmp_db);
}

#[tokio::test]
async fn go_unla_sqlite_drop_in_compatibility_for_auth_chat_and_multi_replica() {
    use mcp_apiserver::auth_store::AuthFailure;
    use mcp_config::app::DatabaseConfig;
    use sea_orm::{ConnectionTrait, Database};

    let tmp_db = std::env::temp_dir().join(format!("bl_mcp_unla_compat_api_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_db);
    let url = format!("sqlite://{}?mode=rwc", tmp_db.display());

    // Pre-seed SQLite with Unla's exact raw tables (`base.sql`), including Go GORM timestamps,
    // NULL tenant description, and legacy `messages` table WITHOUT `reasoning_content`.
    let alice_hash = bcrypt::hash("alice-go-pass", 4).unwrap();
    let raw_db = Database::connect(&url).await.unwrap();
    raw_db
        .execute_unprepared(&format!(
            r#"
            CREATE TABLE users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                username VARCHAR(50),
                password TEXT NOT NULL,
                role VARCHAR(191) NOT NULL DEFAULT 'normal',
                is_active BOOLEAN NOT NULL DEFAULT 1,
                created_at DATETIME,
                updated_at DATETIME
            );
            CREATE UNIQUE INDEX idx_users_username ON users (username);

            CREATE TABLE tenants (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name VARCHAR(50),
                prefix VARCHAR(50),
                description VARCHAR(255),
                is_active BOOLEAN NOT NULL DEFAULT 1,
                created_at DATETIME,
                updated_at DATETIME
            );
            CREATE UNIQUE INDEX idx_tenants_name ON tenants (name);
            CREATE UNIQUE INDEX idx_tenants_prefix ON tenants (prefix);

            CREATE TABLE user_tenants (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                user_id INTEGER NOT NULL,
                tenant_id INTEGER NOT NULL,
                created_at DATETIME,
                updated_at DATETIME
            );
            CREATE UNIQUE INDEX idx_user_tenant ON user_tenants (user_id, tenant_id);

            CREATE TABLE sessions (
                id VARCHAR(64) PRIMARY KEY,
                created_at DATETIME,
                title VARCHAR(255)
            );

            CREATE TABLE messages (
                id VARCHAR(64) PRIMARY KEY,
                session_id VARCHAR(64),
                content TEXT,
                sender VARCHAR(50),
                timestamp DATETIME,
                tool_calls TEXT,
                tool_result TEXT
            );

            INSERT INTO tenants (id, name, prefix, description, is_active, created_at, updated_at)
            VALUES (1, 'default', '/gateway', 'Default tenant', 1, '2026-12-05 14:25:13.123456+08:00', '2026-12-05 14:25:13+08:00');
            INSERT INTO tenants (id, name, prefix, description, is_active, created_at, updated_at)
            VALUES (2, 'acme', '/acme', NULL, 1, '2026-12-05 14:25:13+08:00', '2026-12-05 14:25:13+08:00');

            INSERT INTO users (id, username, password, role, is_active, created_at, updated_at)
            VALUES (10, 'alice', '{alice_hash}', 'normal', 1, '2026-12-05 14:25:13.123456+08:00', '2026-12-05 14:25:13+08:00');
            INSERT INTO user_tenants (user_id, tenant_id, created_at, updated_at)
            VALUES (10, 2, '2026-12-05 14:25:13+08:00', '2026-12-05 14:25:13+08:00');

            INSERT INTO sessions (id, created_at, title)
            VALUES ('sess-go-1', '2026-12-05 14:25:13+08:00', 'Go Session');
            INSERT INTO messages (id, session_id, content, sender, timestamp, tool_calls, tool_result)
            VALUES ('msg-go-1', 'sess-go-1', 'hello from go unla', 'user', '2026-12-05 14:25:13+08:00', NULL, NULL);
            "#
        ))
        .await
        .unwrap();
    drop(raw_db);

    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: tmp_db.to_string_lossy().into_owned(),
        ..Default::default()
    };

    // Connect two independent replicas to the same Unla SQLite DB
    let replica_a = AuthStore::connect(&db_cfg, "admin", "admin-pass").await.unwrap();
    let replica_b = AuthStore::connect(&db_cfg, "admin", "admin-pass").await.unwrap();

    // 1. Existing Go Unla user & tenant (including NULL description) authenticate and resolve identically
    let alice = replica_a
        .authenticate("alice", "alice-go-pass")
        .await
        .expect("alice must auth");
    assert_eq!(alice.role, "normal");
    assert_eq!(alice.tenants, vec!["acme"]);
    let alice_tenants = replica_a.resolve_user_tenants(&alice).await;
    assert_eq!(alice_tenants.len(), 1);
    assert_eq!(alice_tenants[0].name, "acme");
    assert_eq!(alice_tenants[0].prefix, "/acme");
    assert_eq!(alice_tenants[0].description, "");

    // 2. Stateless multi-replica consistency: writes on replica A are immediately visible on replica B
    replica_a
        .create_tenant("beta".into(), "/beta".into(), "Beta Team".into())
        .await
        .unwrap();
    replica_a
        .create_user(
            "bob".into(),
            "bob-pass".into(),
            "normal".into(),
            vec!["beta".into()],
        )
        .await
        .unwrap();

    let bob_from_b = replica_b
        .authenticate("bob", "bob-pass")
        .await
        .expect("replica B must see bob");
    assert_eq!(bob_from_b.tenants, vec!["beta"]);

    // Disabling bob on replica A immediately blocks login on replica B
    replica_a
        .update_user("bob", None, None, Some(false))
        .await
        .unwrap();
    assert_eq!(
        replica_b
            .authenticate_detailed("bob", "bob-pass")
            .await
            .unwrap_err(),
        AuthFailure::UserDisabled
    );

    // 3. ChatStore reads legacy Go Unla `sessions` & `messages` (auto-adding `reasoning_content`)
    //    and shares mutations immediately across replicas
    let chat_a = ChatStore::connect(&db_cfg).await.unwrap();
    let chat_b = ChatStore::connect(&db_cfg).await.unwrap();

    let sessions = chat_a.list_sessions().await;
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].id, "sess-go-1");
    assert_eq!(sessions[0].title, "Go Session");

    let msgs = chat_a.get_messages("sess-go-1").await;
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].content, "hello from go unla");

    chat_a
        .append_message(
            Some("sess-go-1".into()),
            "assistant".into(),
            "reply from rust".into(),
        )
        .await;
    chat_a.set_title("sess-go-1", "Shared Title".into()).await;

    let msgs_b = chat_b.get_messages("sess-go-1").await;
    assert_eq!(msgs_b.len(), 2);
    assert_eq!(msgs_b[1].content, "reply from rust");
    assert_eq!(chat_b.list_sessions().await[0].title, "Shared Title");

    let _ = std::fs::remove_file(&tmp_db);
}

#[tokio::test]
async fn go_unla_jwt_claims_i18n_toml_and_notifier_error_propagation() {
    use aws_lc_rs::hmac;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use mcp_apiserver::i18n::{Lang, init_translations_dir, parse_unla_i18n_toml};
    use mcp_store::error::StoreError;
    use mcp_store::notifier::ReloadNotifier;
    use tokio::sync::broadcast;

    // 1. Strict JWT validation & 1:1 Go Unla claim wire compatibility
    assert!(JwtService::try_new(b"short-key", 3600).is_err());
    assert!(JwtService::try_new(b"valid-secret-key-at-least-32-bytes!", 0).is_err());
    let secret = b"unla-shared-jwt-secret-key-32-bytes!";
    let svc = JwtService::try_new(secret, 3600).unwrap();

    // Rust-issued JWT emits Go Unla claim fields: user_id, username, role, exp, iat, nbf
    let tok = svc.issue(42, "alice", "admin").unwrap();
    let payload_b64 = tok.split('.').nth(1).unwrap();
    let payload_json: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload_b64).unwrap()).unwrap();
    assert_eq!(payload_json["user_id"], 42);
    assert_eq!(payload_json["username"], "alice");
    assert_eq!(payload_json["role"], "admin");
    assert!(payload_json["nbf"].as_i64().unwrap() > 0);
    assert!(payload_json["exp"].as_i64().unwrap() > payload_json["iat"].as_i64().unwrap());

    let verified = svc.verify(&tok).unwrap();
    assert_eq!(verified.user_id, 42);
    assert_eq!(verified.username, "alice");
    assert_eq!(verified.role, "admin");

    // Verify a Go Unla-style token manually signed with HS256
    let now = chrono::Utc::now().timestamp();
    let go_header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let go_payload = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "user_id": 7,
            "username": "go_admin",
            "role": "admin",
            "exp": now + 600,
            "iat": now,
            "nbf": now - 5
        }))
        .unwrap(),
    );
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret);
    let go_sig =
        URL_SAFE_NO_PAD.encode(hmac::sign(&key, format!("{go_header}.{go_payload}").as_bytes()).as_ref());
    let go_claims = svc.verify(&format!("{go_header}.{go_payload}.{go_sig}")).unwrap();
    assert_eq!(go_claims.user_id, 7);
    assert_eq!(go_claims.username, "go_admin");

    // Reject `alg: "none"` even with valid HMAC bytes
    let none_header = URL_SAFE_NO_PAD.encode(br#"{"alg":"none","typ":"JWT"}"#);
    let none_sig =
        URL_SAFE_NO_PAD.encode(hmac::sign(&key, format!("{none_header}.{go_payload}").as_bytes()).as_ref());
    assert!(
        svc.verify(&format!("{none_header}.{go_payload}.{none_sig}"))
            .is_err()
    );

    // Reject future `nbf`
    let future_payload = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&json!({
            "user_id": 7,
            "username": "go_admin",
            "role": "admin",
            "exp": now + 1200,
            "iat": now,
            "nbf": now + 600
        }))
        .unwrap(),
    );
    let future_sig =
        URL_SAFE_NO_PAD.encode(hmac::sign(&key, format!("{go_header}.{future_payload}").as_bytes()).as_ref());
    assert!(
        svc.verify(&format!("{go_header}.{future_payload}.{future_sig}"))
            .is_err()
    );

    // 2. Runtime i18n TOML loader against real `unla/configs/i18n`
    let parsed_en = parse_unla_i18n_toml(include_str!("../../../configs/i18n/en.toml"));
    assert_eq!(
        parsed_en.get("ErrorNamespacePermissionError").map(String::as_str),
        Some("User does not have permission to configure namespace")
    );
    let unla_i18n_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../unla/configs/i18n");
    if unla_i18n_dir.is_dir() {
        let count = init_translations_dir(&unla_i18n_dir).unwrap();
        assert!(count > 40, "expected >40 loaded i18n entries, got {count}");
        assert_eq!(
            Lang::En.msg("ErrorNamespacePermissionError"),
            "User does not have permission to configure namespace"
        );
    }

    // 3. Notifier error propagation returns 500 Internal Server Error matching `mcp.go:594-598`
    struct FailingNotifier(broadcast::Sender<()>);
    impl ReloadNotifier for FailingNotifier {
        fn notify_reload(&self) -> mcp_store::store::BoxFuture<'_, Result<(), StoreError>> {
            Box::pin(async { Err(StoreError::Internal("redis cluster down".into())) })
        }
        fn subscribe(&self) -> broadcast::Receiver<()> {
            self.0.subscribe()
        }
        fn trigger_local(&self) {}
    }
    let (tx, _) = broadcast::channel(4);
    let state = ApiState {
        store: Arc::new(MemoryStore::new()),
        hot_state: HotState::default(),
        tenant_auth: mcp_store::tenant_auth::TenantAuthState::default(),
        auth: AuthStore::with_admin("admin", "secret-pass"),
        jwt: svc,
        chat: ChatStore::new(),
        runtime_cfg: RuntimeWebConfig::default(),
        capabilities: None,
        notifier: Some(Arc::new(FailingNotifier(tx))),
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, apiserver_router(state)).await;
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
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
    assert_eq!(create_res.status(), 500);
    let err_body: Value = create_res.json().await.unwrap();
    assert!(err_body["error"].as_str().unwrap().contains("redis cluster down"));
}

#[tokio::test]
async fn openapi_yaml_preview_metadata_and_editable_name_validation() {
    let (base, _hot) = spawn_apiserver().await;
    let client = reqwest::Client::new();
    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().unwrap();

    // YAML with UTF-8 BOM, Chinese title/description, unquoted numeric version (1.0),
    // and unquoted numeric response code (`200:`).
    let yaml_spec = "\u{feff}openapi: 3.0.3\ninfo:\n  title: 订单查询服务\n  description: 用于查询用户订单和物流详情\n  version: 1.0\nservers:\n  - url: https://orders.internal.example/api\npaths:\n  /orders/{orderId}:\n    get:\n      operationId: get_order\n      summary: 获取订单\n      parameters:\n        - name: orderId\n          in: path\n          required: true\n          schema:\n            type: string\n      responses:\n        200:\n          description: OK\n";

    // 1. Preview via multipart upload (including tricky filename="name.yaml")
    let preview_form = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::text(yaml_spec.to_string())
            .file_name("name.yaml")
            .mime_str("application/x-yaml")
            .unwrap(),
    );
    let prev_resp = client
        .post(format!("{base}/api/openapi/preview"))
        .bearer_auth(token)
        .multipart(preview_form)
        .send()
        .await
        .unwrap();
    assert_eq!(prev_resp.status(), 200);
    let prev_json: Value = prev_resp.json().await.unwrap();
    assert_eq!(prev_json["data"]["name"], "订单查询服务");
    assert_eq!(prev_json["data"]["title"], "订单查询服务");
    assert_eq!(prev_json["data"]["description"], "用于查询用户订单和物流详情");
    assert_eq!(prev_json["data"]["version"], "1.0");
    assert_eq!(prev_json["data"]["specVersion"], "3.0.3");
    assert_eq!(
        prev_json["data"]["baseUrl"],
        "https://orders.internal.example/api"
    );
    assert_eq!(prev_json["data"]["toolsCount"], 1);
    let suggested = prev_json["data"]["suggestedPrefix"].as_str().unwrap();
    assert!(suggested.starts_with("api-") && suggested.is_ascii());

    // 2. Preview YAML without info.title -> name must be empty so UI forces editing
    let untitled_yaml = "openapi: 3.0.0\ninfo:\n  version: 2.3.1\n  summary: OpenAPI 3.1 summary fallback\npaths:\n  /ping:\n    get:\n      responses:\n        200:\n          description: pong\n";
    let prev_untitled: Value = client
        .post(format!("{base}/api/openapi/preview"))
        .bearer_auth(token)
        .header("content-type", "application/yaml")
        .body(untitled_yaml)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(prev_untitled["data"]["name"], "");
    assert_eq!(prev_untitled["data"]["version"], "2.3.1");
    assert_eq!(
        prev_untitled["data"]["description"],
        "OpenAPI 3.1 summary fallback"
    );

    // 3. Import with explicit empty name in multipart form -> 400 Bad Request
    let empty_name_form = reqwest::multipart::Form::new()
        .part(
            "file",
            reqwest::multipart::Part::text(yaml_spec.to_string()).file_name("spec.yaml"),
        )
        .text("tenantName", "default")
        .text("name", "   ");
    let empty_resp = client
        .post(format!("{base}/api/openapi/import"))
        .bearer_auth(token)
        .multipart(empty_name_form)
        .send()
        .await
        .unwrap();
    assert_eq!(empty_resp.status(), 400);

    // 4. Import with user-edited name, description, version via multipart upload
    let ok_form = reqwest::multipart::Form::new()
        .part(
            "file",
            reqwest::multipart::Part::text(yaml_spec.to_string()).file_name("name.yaml"),
        )
        .text("tenantName", "default")
        .text("prefix", "orders-v2")
        .text("name", "订单中心-V2")
        .text("description", "编辑后的订单服务描述")
        .text("version", "2.0.1");
    let ok_resp = client
        .post(format!("{base}/api/openapi/import"))
        .bearer_auth(token)
        .multipart(ok_form)
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), 201);
    let imported: Value = ok_resp.json().await.unwrap();
    assert_eq!(imported["data"]["name"], "订单中心-V2");
    assert_eq!(imported["data"]["servers"][0]["name"], "订单中心-V2");
    assert_eq!(
        imported["data"]["servers"][0]["description"],
        "编辑后的订单服务描述"
    );
    assert_eq!(imported["data"]["servers"][0]["version"], "2.0.1");
    assert_eq!(imported["data"]["routers"][0]["prefix"], "/gateway/orders-v2");
    assert_eq!(imported["data"]["tools"][0]["name"], "get_order");
}

#[tokio::test]
async fn benlai_claims_jwt_option_injects_headers_for_tools_and_http_mcp_servers() {
    let (base, _hot) = spawn_apiserver().await;
    let client = reqwest::Client::new();
    let login: Value = client
        .post(format!("{base}/api/auth/login"))
        .json(&json!({"username":"admin","password":"secret-pass"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().unwrap();

    let yaml = r#"name: benlai-claim-svc
tenant: default
routers:
  - server: rest-srv
    prefix: /gateway/benlai-rest
    auth:
      mode: jwt
      benlaiClaims: true
  - server: other-rest-srv
    prefix: /gateway/other-rest
    auth:
      mode: jwt
  - server: proxy-srv
    prefix: /gateway/benlai-proxy
    auth:
      mode: jwt
      benlaiClaims: true
  - server: other-proxy-srv
    prefix: /gateway/other-proxy
    auth:
      mode: jwt
servers:
  - name: rest-srv
    description: REST service with benlai claims
    allowedTools:
      - query_order
  - name: other-rest-srv
    description: REST service without benlai claims
    allowedTools:
      - other_tool
tools:
  - name: query_order
    method: GET
    endpoint: https://example.com/orders
    headers:
      Content-Type: application/json
    requestBody: ""
    responseBody: "{{.Response.Body}}"
  - name: other_tool
    method: GET
    endpoint: https://example.com/other
    headers:
      Content-Type: application/json
    requestBody: ""
    responseBody: "{{.Response.Body}}"
mcpServers:
  - type: streamable-http
    name: proxy-srv
    url: https://example.com/mcp
    headers:
      X-Custom: keep-me
    policy: onStart
    preinstalled: false
  - type: streamable-http
    name: other-proxy-srv
    url: https://example.com/other-mcp
    headers:
      X-Other: untouched
    policy: onStart
    preinstalled: false
  - type: stdio
    name: local-stdio
    command: echo
    args: ["hi"]
    policy: onDemand
    preinstalled: false
"#;

    let create_res = client
        .post(format!("{base}/api/mcp/configs"))
        .bearer_auth(token)
        .header("content-type", "application/yaml")
        .body(yaml)
        .send()
        .await
        .unwrap();
    assert_eq!(create_res.status(), 201);

    let list: Value = client
        .get(format!("{base}/api/mcp/configs"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cfg = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "benlai-claim-svc")
        .unwrap();

    assert_eq!(cfg["routers"][0]["auth"]["benlaiClaims"], true);
    assert!(cfg["routers"][1]["auth"].get("benlaiClaims").is_none());

    let expected = [
        ("user_mobile", "{{.Request.Claims.user_mobile}}"),
        ("user_sysno", "{{.Request.Claims.user_sysno}}"),
        ("user_name", "{{.Request.Claims.user_name}}"),
        ("user_name_urlencoded", "{{urlquery .Request.Claims.user_name}}"),
        ("employee_id", "{{.Request.Claims.employee_id}}"),
        ("user_email", "{{.Request.Claims.user_email}}"),
        ("dept_code", "{{.Request.Claims.dept_code}}"),
        ("wecom_id", "{{.Request.Claims.wecom_id}}"),
    ];

    // Target REST server's tool gets all 7 Benlai Claim headers
    let tool_headers = cfg["tools"][0]["headers"].as_object().unwrap();
    assert_eq!(tool_headers["Content-Type"], "application/json");
    for (k, v) in expected {
        assert_eq!(tool_headers[k], v, "missing tool header {k}");
    }

    // Unchecked REST server's tool MUST NOT receive Benlai Claim headers
    let other_tool_headers = cfg["tools"][1]["headers"].as_object().unwrap();
    assert_eq!(other_tool_headers.len(), 1);
    assert_eq!(other_tool_headers["Content-Type"], "application/json");

    // Target HTTP MCP server gets all 7 Benlai Claim headers
    let proxy_headers = cfg["mcpServers"][0]["headers"].as_object().unwrap();
    assert_eq!(proxy_headers["X-Custom"], "keep-me");
    for (k, v) in expected {
        assert_eq!(proxy_headers[k], v, "missing mcpServer header {k}");
    }

    // Unchecked HTTP MCP server MUST NOT receive Benlai Claim headers
    let other_proxy_headers = cfg["mcpServers"][1]["headers"].as_object().unwrap();
    assert_eq!(other_proxy_headers.len(), 1);
    assert_eq!(other_proxy_headers["X-Other"], "untouched");

    // STDIO server stays untouched
    assert!(cfg["mcpServers"][2].get("headers").is_none());
}
