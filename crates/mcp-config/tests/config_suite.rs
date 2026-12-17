use mcp_config::env::expand_env_with;
use mcp_config::mcp::MCPConfig;

#[test]
fn parses_and_validates_unla_mock_server_yaml() {
    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let cfg = MCPConfig::from_yaml(yaml).expect("should parse unla proxy-mock-server.yaml");
    cfg.validate().expect("should validate");

    assert_eq!(cfg.name, "mock-server");
    assert_eq!(cfg.tenant, "default");
    assert_eq!(cfg.servers.len(), 1);
    assert_eq!(
        cfg.servers[0].config.get("Cookie").map(String::as_str),
        Some("123")
    );
    assert!(cfg.tools.len() >= 3);

    let schema = cfg.tools[0].to_tool_schema();
    assert_eq!(schema.name, "register_user");
    assert_eq!(schema.input_schema.required, vec!["username", "email"]);
}

#[test]
fn parses_and_validates_unla_proxy_mcp_exp_yaml() {
    let yaml = include_str!("../../../configs/proxy-mcp-exp.yaml");
    let cfg = MCPConfig::from_yaml(yaml).expect("should parse unla proxy-mcp-exp.yaml");
    cfg.validate().expect("should validate");

    assert_eq!(cfg.routers.len(), 3);
    assert_eq!(cfg.mcp_servers.len(), 3);
    assert_eq!(cfg.mcp_servers[0].server_type, "stdio");
    assert_eq!(cfg.mcp_servers[1].server_type, "sse");
    assert_eq!(cfg.mcp_servers[2].server_type, "streamable-http");
}

#[test]
fn expands_env_with_defaults() {
    let input = r#"port: ${MCP_PORT:5235}, host: "${MCP_HOST:localhost}", empty: "${EMPTY_VAR:fallback}""#;
    let expanded = expand_env_with(input, |k| match k {
        "MCP_HOST" => Some("0.0.0.0".into()),
        "EMPTY_VAR" => Some(String::new()),
        _ => None,
    });
    assert_eq!(expanded, r#"port: 5235, host: "0.0.0.0", empty: "fallback""#);
}

#[test]
fn validates_wire_schema_fields_and_global_router_prefixes() {
    use mcp_config::mcp::{RouterConfig, ServerConfig, ToolConfig, validate_mcp_configs};
    use serde_json::json;

    let yaml = r#"
name: demo
tenant: default
routers:
  - server: demo
    prefix: /gateway/demo/
servers:
  - name: demo
    allowedTools:
      - list_tags
tools:
  - name: list_tags
    method: GET
    endpoint: http://example.com
    meta:
      cacheScope: global
    annotations:
      title: List Tags
      readOnlyHint: true
    args:
      - name: tags
        position: ""
        type: array
        items:
          type: string
          enum: ["a", "b", "a"]
"#;
    let cfg = MCPConfig::from_yaml(yaml).unwrap();
    cfg.validate().unwrap();
    let schema_json = serde_json::to_value(cfg.tools[0].to_tool_schema()).unwrap();
    assert_eq!(schema_json["_meta"]["cacheScope"], json!("global"));
    assert_eq!(
        schema_json["inputSchema"]["properties"]["tags"]["items"]["enum"],
        json!(["a", "b"])
    );
    assert_eq!(schema_json["annotations"]["readOnlyHint"], json!(true));
    assert_eq!(schema_json["annotations"]["destructiveHint"], json!(true));
    assert_eq!(schema_json["annotations"]["openWorldHint"], json!(true));

    // Duplicate router prefix across two configs should fail (even with trailing slash difference)
    let mut cfg2 = MCPConfig {
        name: "demo-2".into(),
        tenant: "default".into(),
        routers: vec![RouterConfig {
            server: "s2".into(),
            prefix: "/gateway/demo".into(),
            ..Default::default()
        }],
        servers: vec![ServerConfig {
            name: "s2".into(),
            ..Default::default()
        }],
        tools: vec![ToolConfig {
            name: "t".into(),
            method: "GET".into(),
            endpoint: "http://example.com".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(validate_mcp_configs(&[cfg.clone(), cfg2.clone()]).is_err());

    // Unknown allowedTool must fail validation
    cfg2.servers[0].allowed_tools = vec!["nonexistent".into()];
    assert!(cfg2.validate().is_err());
}

#[test]
fn parses_real_unla_gateway_and_apiserver_yaml_files() {
    use mcp_config::app::{ApiServerAppConfig, GatewayAppConfig};

    let gw_raw = include_str!("../../../configs/mcp-gateway.yaml");
    let gw = GatewayAppConfig::from_yaml_with_env(gw_raw).expect("should parse configs/mcp-gateway.yaml");
    assert_eq!(gw.port, 5235);
    assert_eq!(gw.session.redis.topic, "mcp-gateway:session");
    assert!(
        gw.tool_access
            .internal_network
            .allowlist
            .contains(&"localhost".to_string())
    );
    assert!(gw.auth.cors.is_some());
    assert_eq!(gw.metrics.namespace, "mcp_gateway");

    let api_raw = include_str!("../../../configs/apiserver.yaml");
    let api = ApiServerAppConfig::from_yaml_with_env(api_raw).expect("should parse configs/apiserver.yaml");
    assert_eq!(api.super_admin.username, "admin");
    assert_eq!(api.storage.revision_history_limit, 10);
    assert_eq!(api.web.api_base_url, "/api");
    assert_eq!(api.web.direct_mcp_gateway_modifier, ":5235");

    // Verify flexible StringMap parsing (CSV + JSON + YAML map)
    let capture_csv = r#"
tracing:
  capture:
    downstream_request:
      enabled: true
      include_fields: "uid={{.Args.uid}}, tenant={{.Request.Headers.X-Tenant}}"
"#;
    let gw_csv = GatewayAppConfig::from_yaml_with_env(capture_csv).unwrap();
    assert_eq!(
        gw_csv
            .tracing
            .capture
            .downstream_request
            .include_fields
            .get("uid")
            .map(String::as_str),
        Some("{{.Args.uid}}")
    );
    assert_eq!(
        gw_csv
            .tracing
            .capture
            .downstream_request
            .include_fields
            .get("tenant")
            .map(String::as_str),
        Some("{{.Request.Headers.X-Tenant}}")
    );
}

#[test]
fn own_configs_match_unla_schema_and_defaults() {
    use mcp_config::app::{ApiServerAppConfig, GatewayAppConfig};
    use mcp_config::env::parse_dotenv;

    let own_gw = GatewayAppConfig::from_yaml_with_env(include_str!("../../../configs/mcp-gateway.yaml"))
        .expect("own configs/mcp-gateway.yaml must parse");
    let unla_configs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../unla/configs");
    if let (Ok(unla_gw_raw), Ok(unla_api_raw)) = (
        std::fs::read_to_string(unla_configs.join("mcp-gateway.yaml")),
        std::fs::read_to_string(unla_configs.join("apiserver.yaml")),
    ) {
        let unla_gw = GatewayAppConfig::from_yaml_with_env(&unla_gw_raw)
            .expect("unla configs/mcp-gateway.yaml must parse");
        // Every field except optional `storage.disk.path` extension must match Unla defaults 1:1.
        assert_eq!(own_gw.port, unla_gw.port);
        assert_eq!(own_gw.pid, unla_gw.pid);
        assert_eq!(own_gw.reload_interval, unla_gw.reload_interval);
        assert_eq!(own_gw.reload_switch, unla_gw.reload_switch);
        assert_eq!(own_gw.logger, unla_gw.logger);
        assert_eq!(own_gw.tracing, unla_gw.tracing);
        assert_eq!(own_gw.storage.storage_type, unla_gw.storage.storage_type);
        assert_eq!(own_gw.storage.database, unla_gw.storage.database);
        assert_eq!(own_gw.storage.api, unla_gw.storage.api);
        assert_eq!(own_gw.notifier, unla_gw.notifier);
        assert_eq!(own_gw.session, unla_gw.session);
        assert_eq!(own_gw.auth, unla_gw.auth);
        assert_eq!(own_gw.forward, unla_gw.forward);
        assert_eq!(own_gw.tool_access, unla_gw.tool_access);
        assert_eq!(own_gw.metrics, unla_gw.metrics);

        let own_api = ApiServerAppConfig::from_yaml_with_env(include_str!("../../../configs/apiserver.yaml"))
            .expect("own configs/apiserver.yaml must parse");
        let unla_api = ApiServerAppConfig::from_yaml_with_env(&unla_api_raw)
            .expect("unla configs/apiserver.yaml must parse");
        assert_eq!(own_api.logger, unla_api.logger);
        assert_eq!(own_api.i18n, unla_api.i18n);
        assert_eq!(own_api.super_admin, unla_api.super_admin);
        assert_eq!(own_api.database, unla_api.database);
        assert_eq!(own_api.storage.storage_type, unla_api.storage.storage_type);
        assert_eq!(own_api.storage.database, unla_api.storage.database);
        assert_eq!(
            own_api.storage.revision_history_limit,
            unla_api.storage.revision_history_limit
        );
        assert_eq!(own_api.notifier, unla_api.notifier);
        assert_eq!(own_api.jwt, unla_api.jwt);
        assert_eq!(own_api.web, unla_api.web);
        assert_eq!(own_api.mcp, unla_api.mcp);
    }

    // Verify own example configs validate cleanly
    let mock_cfg = MCPConfig::from_yaml(include_str!("../../../configs/proxy-mock-server.yaml")).unwrap();
    mock_cfg.validate().unwrap();
    let exp_cfg = MCPConfig::from_yaml(include_str!("../../../configs/proxy-mcp-exp.yaml")).unwrap();
    exp_cfg.validate().unwrap();

    // Verify Docker Compose unified gateway.yaml parses cleanly for both Gateway and ApiServer
    let docker_yaml = include_str!("../../../deploy/docker/gateway.yaml");
    let docker_gw =
        GatewayAppConfig::from_yaml_with_env(docker_yaml).expect("deploy/docker/gateway.yaml gateway parse");
    let docker_api = ApiServerAppConfig::from_yaml_with_env(docker_yaml)
        .expect("deploy/docker/gateway.yaml apiserver parse");
    assert_eq!(docker_gw.storage.database.db_type, "postgres");
    assert_eq!(docker_api.database.dbname, "gateway-opc");
    assert_eq!(docker_api.web.direct_mcp_gateway_modifier, ":3071");

    // Verify `.env` parser
    let parsed = parse_dotenv("# comment\nexport FOO=\"bar\"\nBAZ='qux'\nPLAIN=123\n");
    assert_eq!(parsed.get("FOO").map(String::as_str), Some("bar"));
    assert_eq!(parsed.get("BAZ").map(String::as_str), Some("qux"));
    assert_eq!(parsed.get("PLAIN").map(String::as_str), Some("123"));
}
