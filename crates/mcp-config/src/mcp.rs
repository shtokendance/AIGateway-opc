use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::error::ConfigError;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MCPConfig {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tenant: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
    #[serde(default)]
    pub routers: Vec<RouterConfig>,
    #[serde(default)]
    pub servers: Vec<ServerConfig>,
    #[serde(default)]
    pub tools: Vec<ToolConfig>,
    #[serde(default)]
    pub prompts: Vec<PromptConfig>,
    #[serde(default)]
    #[serde(alias = "mcp_servers")]
    pub mcp_servers: Vec<MCPServerConfig>,
}

pub const BENLAI_CLAIM_HEADERS: &[(&str, &str)] = &[
    ("user_mobile", "{{.Request.Claims.user_mobile}}"),
    ("user_sysno", "{{.Request.Claims.user_sysno}}"),
    ("user_name", "{{.Request.Claims.user_name}}"),
    ("employee_id", "{{.Request.Claims.employee_id}}"),
    ("user_email", "{{.Request.Claims.user_email}}"),
    ("dept_code", "{{.Request.Claims.dept_code}}"),
    ("wecom_id", "{{.Request.Claims.wecom_id}}"),
];

impl MCPConfig {
    pub fn from_yaml(yaml_str: &str) -> Result<Self, ConfigError> {
        Ok(serde_yaml::from_str(yaml_str)?)
    }

    /// Normalizes `auth.benlai_claims` and, for each JWT router with `benlai_claims: true`,
    /// injects the 7 Benlai Claim templates ONLY into that router's target server:
    /// - REST `servers[].allowed_tools`: injected into `tools[].headers`
    /// - HTTP/SSE `mcp_servers[]`: injected into `headers`
    /// - STDIO `mcp_servers[]`: injected into `args` as `--<key>={{.Request.Claims.<key>}}`
    pub fn apply_benlai_claim_headers(&mut self) {
        let mut enabled_servers: HashSet<String> = HashSet::new();
        for router in &mut self.routers {
            if let Some(auth) = &mut router.auth {
                if auth.mode.eq_ignore_ascii_case("jwt") {
                    if auth.benlai_claims && !router.server.trim().is_empty() {
                        enabled_servers.insert(router.server.clone());
                    }
                } else {
                    auth.benlai_claims = false;
                }
            }
        }
        if enabled_servers.is_empty() {
            return;
        }
        let mut enabled_tools: HashSet<String> = HashSet::new();
        for server in &self.servers {
            if enabled_servers.contains(&server.name) {
                for tool_name in &server.allowed_tools {
                    enabled_tools.insert(tool_name.clone());
                }
            }
        }
        for tool in &mut self.tools {
            if enabled_tools.contains(&tool.name) {
                for (k, v) in BENLAI_CLAIM_HEADERS {
                    if tool.headers.get(*k).is_none_or(|s| s.trim().is_empty()) {
                        tool.headers.insert((*k).to_string(), (*v).to_string());
                    }
                }
            }
        }
        for ms in &mut self.mcp_servers {
            if !enabled_servers.contains(&ms.name) {
                continue;
            }
            if matches!(ms.server_type.as_str(), "sse" | "streamable-http") {
                for (k, v) in BENLAI_CLAIM_HEADERS {
                    if ms.headers.get(*k).is_none_or(|s| s.trim().is_empty()) {
                        ms.headers.insert((*k).to_string(), (*v).to_string());
                    }
                }
            } else if ms.server_type == "stdio" {
                for (k, v) in BENLAI_CLAIM_HEADERS {
                    let prefix = format!("--{k}=");
                    let arg_val = format!("--{k}={v}");
                    let existing = ms.args.iter().find(|a| a.starts_with(&prefix));
                    if existing.is_none_or(|a| a[prefix.len()..].trim().is_empty()) {
                        ms.args.retain(|a| !a.starts_with(&prefix));
                        ms.args.push(arg_val);
                    }
                }
            }
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() {
            return Err(ConfigError::Validation("config name is required".into()));
        }
        if self.name.chars().count() > 50 {
            return Err(ConfigError::Validation(format!(
                "config name '{}' exceeds maximum length of 50 characters",
                self.name
            )));
        }

        let mut server_names = HashSet::new();
        for s in &self.servers {
            if !server_names.insert(s.name.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate server name: {}",
                    s.name
                )));
            }
        }
        for ms in &self.mcp_servers {
            if !server_names.insert(ms.name.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate mcpServer name: {}",
                    ms.name
                )));
            }
            ms.validate()?;
        }

        for r in &self.routers {
            if !server_names.contains(r.server.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "router '{}' references unknown server '{}'",
                    r.prefix, r.server
                )));
            }
        }

        let mut tool_names = HashSet::new();
        for t in &self.tools {
            if !tool_names.insert(t.name.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate tool name: {}",
                    t.name
                )));
            }
            for arg in &t.args {
                match arg.position.as_str() {
                    "" | "header" | "query" | "path" | "body" | "form-data" => {}
                    other => {
                        return Err(ConfigError::Validation(format!(
                            "tool '{}' arg '{}' has invalid position '{}'",
                            t.name, arg.name, other
                        )));
                    }
                }
            }
        }

        for s in &self.servers {
            for allowed in &s.allowed_tools {
                if !tool_names.contains(allowed.as_str()) {
                    return Err(ConfigError::Validation(format!(
                        "server '{}' allowedTools references unknown tool '{}'",
                        s.name, allowed
                    )));
                }
            }
        }

        Ok(())
    }
}

/// Normalize a router prefix by trimming trailing slashes (except preserving root `/`).
pub fn normalize_router_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim();
    if trimmed == "/" {
        return "/".into();
    }
    let no_trail = trimmed.trim_end_matches('/');
    if no_trail.is_empty() {
        "/".into()
    } else if no_trail.starts_with('/') {
        no_trail.to_string()
    } else {
        format!("/{no_trail}")
    }
}

/// Cross-configuration validation matching `unla/internal/common/config/validator.go:ValidateMCPConfigs`.
/// Checks each config individually and rejects duplicate router prefixes across all active configs.
pub fn validate_mcp_configs(configs: &[MCPConfig]) -> Result<(), ConfigError> {
    let mut seen_prefixes: HashSet<String> = HashSet::new();
    for cfg in configs {
        if cfg.deleted_at.is_some() {
            continue;
        }
        cfg.validate()?;
        for router in &cfg.routers {
            let norm = normalize_router_prefix(&router.prefix);
            if !seen_prefixes.insert(norm.clone()) {
                return Err(ConfigError::Validation(format!(
                    "duplicate router prefix '{}' in config '{}'",
                    norm, cfg.name
                )));
            }
        }
    }
    Ok(())
}

/// Merge an updated or deleted `MCPConfig` into an existing slice, matching `unla/internal/common/config/mcp.go:MergeConfigs`.
pub fn merge_configs(existing: &[MCPConfig], next: &MCPConfig) -> Vec<MCPConfig> {
    let mut out: Vec<MCPConfig> = existing
        .iter()
        .filter(|c| !(c.tenant == next.tenant && c.name == next.name))
        .cloned()
        .collect();
    if next.deleted_at.is_none() {
        out.push(next.clone());
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterConfig {
    pub server: String,
    pub prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "sse_prefix")]
    pub sse_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cors: Option<CORSConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CORSConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "allow_origins")]
    pub allow_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "allow_methods")]
    pub allow_methods: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "allow_headers")]
    pub allow_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "expose_headers")]
    pub expose_headers: Vec<String>,
    #[serde(default)]
    #[serde(alias = "allow_credentials")]
    pub allow_credentials: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthConfig {
    pub mode: String,
    #[serde(default, skip_serializing_if = "is_false")]
    #[serde(alias = "benlai_claims")]
    pub benlai_claims: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    pub host: String,
    pub port: u16,
    #[serde(rename = "type")]
    pub proxy_type: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "allowed_tools")]
    pub allowed_tools: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub config: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolConfig {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub method: String,
    pub endpoint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgConfig>,
    #[serde(default)]
    #[serde(alias = "request_body")]
    pub request_body: String,
    #[serde(default)]
    #[serde(alias = "response_body")]
    pub response_body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "input_schema")]
    pub input_schema: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOverrideConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MCPServerConfig {
    #[serde(rename = "type")]
    pub server_type: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "instructions_mode")]
    pub instructions_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub env: BTreeMap<String, String>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub policy: String,
    #[serde(default)]
    pub preinstalled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "allowed_tools")]
    pub allowed_tools: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[serde(alias = "tool_overrides")]
    pub tool_overrides: BTreeMap<String, ToolOverrideConfig>,
    #[serde(
        default,
        deserialize_with = "deserialize_string_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub config: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
}

impl MCPServerConfig {
    /// Validate an upstream proxy MCP server definition independently (used both by
    /// `MCPConfig::validate` and design-time `POST /api/mcp/servers/probe`).
    pub fn validate(&self) -> Result<(), ConfigError> {
        match self.server_type.as_str() {
            "stdio" if self.command.as_deref().unwrap_or("").trim().is_empty() => {
                return Err(ConfigError::Validation(format!(
                    "stdio mcpServer '{}' requires command",
                    self.name
                )));
            }
            "sse" | "streamable-http" if self.url.as_deref().unwrap_or("").trim().is_empty() => {
                return Err(ConfigError::Validation(format!(
                    "{} mcpServer '{}' requires url",
                    self.server_type, self.name
                )));
            }
            "stdio" | "sse" | "streamable-http" => {}
            other => {
                return Err(ConfigError::Validation(format!(
                    "unsupported mcpServer type '{}' for '{}'",
                    other, self.name
                )));
            }
        }

        if let Some(mode) = &self.instructions_mode {
            let trimmed = mode.trim();
            if !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("replace")
                && !trimmed.eq_ignore_ascii_case("append")
            {
                return Err(ConfigError::Validation(format!(
                    "mcpServer '{}' has invalid instructionsMode '{}' (expected 'replace' or 'append')",
                    self.name, mode
                )));
            }
        }

        if let Some(proxy) = &self.proxy {
            if self.server_type == "stdio" {
                return Err(ConfigError::Validation(format!(
                    "stdio mcpServer '{}' cannot configure proxy",
                    self.name
                )));
            }
            if proxy.host.trim().is_empty() || proxy.port == 0 {
                return Err(ConfigError::Validation(format!(
                    "mcpServer '{}' proxy requires non-empty host and port > 0",
                    self.name
                )));
            }
            let ptype = proxy.proxy_type.trim().to_ascii_lowercase();
            if !matches!(ptype.as_str(), "" | "http" | "https" | "socks5" | "socks5h") {
                return Err(ConfigError::Validation(format!(
                    "mcpServer '{}' has unsupported proxy type '{}'",
                    self.name, proxy.proxy_type
                )));
            }
        }

        if let Some(allowed) = &self.allowed_tools {
            for entry in allowed {
                if entry.trim().is_empty() {
                    return Err(ConfigError::Validation(format!(
                        "mcpServer '{}' allowedTools contains empty tool name",
                        self.name
                    )));
                }
            }
        }

        for (tool_name, ov) in &self.tool_overrides {
            if tool_name.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "mcpServer '{}' toolOverrides contains empty tool name key",
                    self.name
                )));
            }
            if let Some(schema) = &ov.input_schema
                && !schema.is_object()
            {
                return Err(ConfigError::Validation(format!(
                    "mcpServer '{}' toolOverrides['{}'].inputSchema must be a JSON object",
                    self.name, tool_name
                )));
            }
        }

        Ok(())
    }

    /// Returns whether `tool_name` is permitted by `allowed_tools` (`None` permits all).
    pub fn is_tool_allowed(&self, tool_name: &str) -> bool {
        match &self.allowed_tools {
            None => true,
            Some(allowed) => allowed.iter().any(|n| n == tool_name),
        }
    }

    /// Applies configured `tool_overrides` onto a single tool JSON object from `tools/list`.
    pub fn apply_tool_override(&self, tool: &mut Value) {
        let Some(name) = tool.get("name").and_then(Value::as_str).map(ToOwned::to_owned) else {
            return;
        };
        let Some(ov) = self.tool_overrides.get(&name) else {
            return;
        };
        let Some(obj) = tool.as_object_mut() else {
            return;
        };

        if let Some(desc) = &ov.description {
            obj.insert("description".to_string(), Value::String(desc.clone()));
        }
        if let Some(schema) = &ov.input_schema {
            obj.insert("inputSchema".to_string(), schema.clone());
        }
        merge_json_object(obj, "annotations", ov.annotations.as_ref());
        merge_json_object(obj, "_meta", ov.meta.as_ref());
    }

    /// Filters and overrides an upstream `tools/list` array according to `allowed_tools` and `tool_overrides`.
    pub fn apply_tools_list_policy(&self, tools: &mut Vec<Value>) {
        if self.allowed_tools.is_some() {
            tools.retain(|item| {
                item.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| self.is_tool_allowed(name))
            });
        }
        for item in tools.iter_mut() {
            self.apply_tool_override(item);
        }
    }

    /// Merges configured `tool_overrides[tool_name].meta` into a `tools/call` result's `_meta`.
    pub fn apply_tool_call_meta(&self, tool_name: &str, result: &mut Value) {
        let Some(ov) = self.tool_overrides.get(tool_name) else {
            return;
        };
        if let Some(obj) = result.as_object_mut() {
            merge_json_object(obj, "_meta", ov.meta.as_ref());
        }
    }

    /// Computes a deterministic 64-bit FNV-1a hex fingerprint over upstream connection settings
    /// so cached Streamable/SSE connections invalidate automatically on hot reload.
    pub fn upstream_fingerprint(&self) -> String {
        let bytes = serde_json::to_vec(&(
            &self.server_type,
            &self.url,
            &self.command,
            &self.args,
            &self.proxy,
            &self.config,
            &self.headers,
            &self.env,
        ))
        .unwrap_or_default();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{h:016x}")
    }

    /// Returns true if any `config`, `env`, `args`, `headers`, or `url` field references `.Request`.
    pub fn uses_request_templates(&self) -> bool {
        self.config.values().any(|v| v.contains(".Request"))
            || self.env.values().any(|v| v.contains(".Request"))
            || self.args.iter().any(|a| a.contains(".Request"))
            || self.headers.values().any(|v| v.contains(".Request"))
            || self.url.as_deref().is_some_and(|u| u.contains(".Request"))
    }
}

fn merge_json_object(target: &mut Map<String, Value>, field: &str, patch: Option<&BTreeMap<String, Value>>) {
    let Some(patch) = patch.filter(|m| !m.is_empty()) else {
        return;
    };
    let mut merged = match target.get(field) {
        Some(Value::Object(existing)) => existing.clone(),
        _ => Map::new(),
    };
    for (k, v) in patch {
        if v.is_null() {
            merged.remove(k);
        } else {
            merged.insert(k.clone(), v.clone());
        }
    }
    if merged.is_empty() {
        target.remove(field);
    } else {
        target.insert(field.to_string(), Value::Object(merged));
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArgConfig {
    pub name: String,
    pub position: String,
    #[serde(default)]
    pub required: bool,
    #[serde(rename = "type")]
    pub arg_type: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, deserialize_with = "deserialize_string_or_scalar")]
    pub default: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<ItemsConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemsConfig {
    #[serde(rename = "type", default)]
    pub item_type: String,
    #[serde(
        rename = "enum",
        alias = "enumValues",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub enum_values: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<ItemsConfig>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptConfig {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub arguments: Vec<PromptArgument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[serde(alias = "prompt_response")]
    pub prompt_response: Vec<PromptResponse>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptArgument {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResponse {
    pub role: String,
    pub content: PromptResponseContent,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptResponseContent {
    #[serde(rename = "type")]
    pub content_type: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptSchema {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<PromptArgument>,
}

impl PromptConfig {
    pub fn to_prompt_schema(&self) -> PromptSchema {
        PromptSchema {
            name: self.name.clone(),
            description: self.description.clone(),
            arguments: self.arguments.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSchema {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub input_schema: ToolInputSchema,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<BTreeMap<String, Value>>,
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolInputSchema {
    #[serde(rename = "type")]
    pub schema_type: String,
    pub properties: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required: Vec<String>,
    #[serde(default)]
    pub title: String,
}

fn items_config_to_json(items_cfg: &ItemsConfig) -> Value {
    let mut items = Map::new();
    if !items_cfg.enum_values.is_empty() {
        let mut seen = HashSet::new();
        let deduped: Vec<Value> = items_cfg
            .enum_values
            .iter()
            .filter(|v| seen.insert((*v).clone()))
            .cloned()
            .map(Value::String)
            .collect();
        items.insert("enum".into(), Value::Array(deduped));
    } else {
        if !items_cfg.item_type.is_empty() {
            items.insert("type".into(), Value::String(items_cfg.item_type.clone()));
        }
        if let Some(props) = &items_cfg.properties {
            let obj: Map<String, Value> = props.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            items.insert("properties".into(), Value::Object(obj));
        }
        if !items_cfg.required.is_empty() {
            items.insert(
                "required".into(),
                Value::Array(items_cfg.required.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(nested) = &items_cfg.items {
            items.insert("items".into(), items_config_to_json(nested));
        }
    }
    Value::Object(items)
}

impl ToolConfig {
    pub fn to_tool_schema(&self) -> ToolSchema {
        let mut properties = Map::new();
        let mut required = Vec::new();

        for arg in &self.args {
            let mut prop = Map::new();
            prop.insert("type".into(), Value::String(arg.arg_type.clone()));
            prop.insert("description".into(), Value::String(arg.description.clone()));

            if arg.arg_type == "array" {
                let items_val = arg.items.as_ref().map(items_config_to_json).unwrap_or_else(|| {
                    let mut empty = Map::new();
                    empty.insert("type".into(), Value::String(String::new()));
                    Value::Object(empty)
                });
                prop.insert("items".into(), items_val);
            }

            properties.insert(arg.name.clone(), Value::Object(prop));
            if arg.required {
                required.push(arg.name.clone());
            }
        }

        if let Some(extra) = &self.input_schema {
            for (k, v) in extra {
                properties.insert(k.clone(), v.clone());
            }
        }

        let annotations = self.annotations.as_ref().map(|raw| {
            let mut normalized = raw.clone();
            normalized
                .entry("title".into())
                .or_insert_with(|| Value::String(String::new()));
            normalized
                .entry("destructiveHint".into())
                .or_insert(Value::Bool(true));
            normalized
                .entry("idempotentHint".into())
                .or_insert(Value::Bool(false));
            normalized
                .entry("openWorldHint".into())
                .or_insert(Value::Bool(true));
            normalized
                .entry("readOnlyHint".into())
                .or_insert(Value::Bool(false));
            normalized
        });

        ToolSchema {
            name: self.name.clone(),
            description: self.description.clone().unwrap_or_default(),
            input_schema: ToolInputSchema {
                schema_type: "object".into(),
                properties,
                required,
                title: String::new(),
            },
            annotations,
            meta: self.meta.clone(),
        }
    }
}

fn scalar_to_string(v: serde_yaml::Value) -> String {
    match v {
        serde_yaml::Value::Null => String::new(),
        serde_yaml::Value::Bool(b) => b.to_string(),
        serde_yaml::Value::Number(n) => n.to_string(),
        serde_yaml::Value::String(s) => s,
        other => serde_yaml::to_string(&other)
            .unwrap_or_default()
            .trim()
            .to_string(),
    }
}

fn deserialize_string_or_scalar<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    let v = serde_yaml::Value::deserialize(deserializer)?;
    Ok(scalar_to_string(v))
}

fn deserialize_string_map<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw: Option<BTreeMap<String, serde_yaml::Value>> = Option::deserialize(deserializer)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, scalar_to_string(v)))
        .collect())
}
