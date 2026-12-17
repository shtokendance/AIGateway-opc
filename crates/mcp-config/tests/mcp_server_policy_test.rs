use mcp_config::mcp::{MCPConfig, MCPServerConfig, ProxyConfig};
use serde_json::json;

#[test]
fn mcp_server_allowed_tools_three_states_overrides_and_validation() {
    // 1. Three-state allowedTools roundtrip: None (all) vs Some([]) (deny all) vs Some(["a"])
    let yaml_none = r#"
name: three-states
tenant: default
routers:
  - server: up-all
    prefix: /gateway/all
  - server: up-none
    prefix: /gateway/none
  - server: up-one
    prefix: /gateway/one
servers:
  - name: rest-srv
    instructions: "Use email format."
mcpServers:
  - type: streamable-http
    name: up-all
    url: https://example.com/mcp
    description: "Upstream MCP"
    version: "1.2.0"
    instructions: "Follow rules."
    instructionsMode: append
    config:
      region: cn-east
      port: 8443
    proxy:
      type: socks5h
      host: proxy.internal
      port: 1080
  - type: sse
    name: up-none
    url: https://example.com/sse
    allowedTools: []
  - type: stdio
    name: up-one
    command: python3
    args: ["-m", "srv"]
    allowedTools: ["search"]
    toolOverrides:
      search:
        description: "Gateway search"
        inputSchema:
          type: object
          properties:
            query: { type: string }
          required: ["query"]
        annotations:
          readOnlyHint: true
          oldHint: null
        meta:
          source: gateway
          dropMe: null
"#;
    let cfg = MCPConfig::from_yaml(yaml_none).expect("parse three-states");
    cfg.validate().expect("validate three-states");

    assert_eq!(cfg.servers[0].instructions.as_deref(), Some("Use email format."));
    assert_eq!(cfg.mcp_servers[0].allowed_tools, None);
    assert!(cfg.mcp_servers[0].is_tool_allowed("anything"));
    assert_eq!(
        cfg.mcp_servers[0].config.get("port").map(String::as_str),
        Some("8443")
    );
    assert_eq!(cfg.mcp_servers[0].instructions_mode.as_deref(), Some("append"));
    assert_eq!(cfg.mcp_servers[0].proxy.as_ref().map(|p| p.port), Some(1080));

    assert_eq!(cfg.mcp_servers[1].allowed_tools, Some(vec![]));
    assert!(!cfg.mcp_servers[1].is_tool_allowed("anything"));

    assert_eq!(cfg.mcp_servers[2].allowed_tools, Some(vec!["search".to_string()]));
    assert!(cfg.mcp_servers[2].is_tool_allowed("search"));
    assert!(!cfg.mcp_servers[2].is_tool_allowed("delete"));

    // Serialization preserves Some([]) vs None distinction
    let re_yaml = serde_yaml::to_string(&cfg).unwrap();
    let reparsed = MCPConfig::from_yaml(&re_yaml).unwrap();
    assert_eq!(reparsed.mcp_servers[0].allowed_tools, None);
    assert_eq!(reparsed.mcp_servers[1].allowed_tools, Some(vec![]));
    assert_eq!(
        reparsed.mcp_servers[2].allowed_tools,
        Some(vec!["search".to_string()])
    );

    // 2. apply_tools_list_policy + apply_tool_call_meta
    let mut tools = vec![
        json!({
            "name": "search",
            "description": "Original",
            "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } } },
            "annotations": { "title": "Orig", "oldHint": true },
            "_meta": { "upstream": 1, "dropMe": "bye" }
        }),
        json!({
            "name": "delete",
            "description": "Dangerous"
        }),
    ];
    cfg.mcp_servers[2].apply_tools_list_policy(&mut tools);
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "search");
    assert_eq!(tools[0]["description"], "Gateway search");
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["query"]));
    assert_eq!(tools[0]["annotations"]["title"], "Orig");
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], json!(true));
    assert!(tools[0]["annotations"].get("oldHint").is_none());
    assert_eq!(tools[0]["_meta"]["upstream"], 1);
    assert_eq!(tools[0]["_meta"]["source"], "gateway");
    assert!(tools[0]["_meta"].get("dropMe").is_none());

    let mut call_res = json!({
        "content": [{ "type": "text", "text": "ok" }],
        "_meta": { "upstream": "yes", "dropMe": "gone" }
    });
    cfg.mcp_servers[2].apply_tool_call_meta("search", &mut call_res);
    assert_eq!(call_res["_meta"]["upstream"], "yes");
    assert_eq!(call_res["_meta"]["source"], "gateway");
    assert!(call_res["_meta"].get("dropMe").is_none());

    // 3. upstream_fingerprint changes on connection setting changes
    let base_fp = cfg.mcp_servers[0].upstream_fingerprint();
    let mut modified = cfg.mcp_servers[0].clone();
    modified.config.insert("region".into(), "us-west".into());
    assert_ne!(base_fp, modified.upstream_fingerprint());

    let mut modified_proxy = cfg.mcp_servers[0].clone();
    modified_proxy.proxy.as_mut().unwrap().port = 1081;
    assert_ne!(base_fp, modified_proxy.upstream_fingerprint());

    // 4. Validation failures
    let bad_stdio_proxy = MCPServerConfig {
        server_type: "stdio".into(),
        name: "bad".into(),
        command: Some("python3".into()),
        proxy: Some(ProxyConfig {
            host: "127.0.0.1".into(),
            port: 8080,
            proxy_type: "http".into(),
        }),
        ..Default::default()
    };
    assert!(bad_stdio_proxy.validate().is_err());

    let bad_proxy_port = MCPServerConfig {
        server_type: "sse".into(),
        name: "bad".into(),
        url: Some("https://example.com/sse".into()),
        proxy: Some(ProxyConfig {
            host: "proxy.local".into(),
            port: 0,
            proxy_type: "http".into(),
        }),
        ..Default::default()
    };
    assert!(bad_proxy_port.validate().is_err());

    let bad_proxy_type = MCPServerConfig {
        server_type: "sse".into(),
        name: "bad".into(),
        url: Some("https://example.com/sse".into()),
        proxy: Some(ProxyConfig {
            host: "proxy.local".into(),
            port: 8080,
            proxy_type: "ftp".into(),
        }),
        ..Default::default()
    };
    assert!(bad_proxy_type.validate().is_err());

    let bad_mode = MCPServerConfig {
        server_type: "sse".into(),
        name: "bad".into(),
        url: Some("https://example.com/sse".into()),
        instructions_mode: Some("merge".into()),
        ..Default::default()
    };
    assert!(bad_mode.validate().is_err());

    let bad_allowed = MCPServerConfig {
        server_type: "sse".into(),
        name: "bad".into(),
        url: Some("https://example.com/sse".into()),
        allowed_tools: Some(vec!["  ".into()]),
        ..Default::default()
    };
    assert!(bad_allowed.validate().is_err());

    let bad_schema_yaml = r#"
type: sse
name: bad
url: https://example.com/sse
toolOverrides:
  search:
    inputSchema: "not-an-object"
"#;
    let bad_schema: MCPServerConfig = serde_yaml::from_str(bad_schema_yaml).unwrap();
    assert!(bad_schema.validate().is_err());
}

#[test]
fn apply_benlai_claim_headers_injects_stdio_cli_args_idempotently() {
    let yaml = r#"
name: benlai-stdio-svc
tenant: default
routers:
  - server: stdio-targeted
    prefix: /gateway/stdio-yes
    auth:
      mode: jwt
      benlaiClaims: true
  - server: stdio-untouched
    prefix: /gateway/stdio-no
    auth:
      mode: jwt
      benlaiClaims: false
mcpServers:
  - type: stdio
    name: stdio-targeted
    command: python3
    args:
      - srv.py
      - --user_mobile=stale
  - type: stdio
    name: stdio-untouched
    command: python3
    args:
      - other.py
"#;
    let mut cfg = MCPConfig::from_yaml(yaml).unwrap();
    cfg.apply_benlai_claim_headers();
    // Idempotent on second invocation
    cfg.apply_benlai_claim_headers();

    let targeted = &cfg.mcp_servers[0];
    assert_eq!(targeted.args.len(), 8);
    assert_eq!(targeted.args[0], "srv.py");
    assert_eq!(targeted.args[1], "--user_mobile={{.Request.Claims.user_mobile}}");
    assert!(
        targeted
            .args
            .contains(&"--wecom_id={{.Request.Claims.wecom_id}}".to_string())
    );
    assert!(targeted.uses_request_templates());

    let untouched = &cfg.mcp_servers[1];
    assert_eq!(untouched.args, vec!["other.py"]);
    assert!(!untouched.uses_request_templates());
}
