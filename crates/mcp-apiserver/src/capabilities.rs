use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use mcp_config::mcp::{MCPConfig, MCPServerConfig};
use mcp_core::error::CoreError;
use mcp_core::executor::{HttpExecutor, ProxyUpstreamOptions};
use mcp_core::protocol::{JsonRpcRequest, PROTOCOL_VERSION, UpstreamProbeData};
use mcp_core::stdio::StdioPool;
use mcp_store::store::ConfigStore;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::RwLock;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerCapabilities {
    pub tools: Vec<Value>,
    pub prompts: Vec<Value>,
    pub resources: Vec<Value>,
    pub resource_templates: Vec<Value>,
    #[serde(default)]
    pub last_synced: String,
    #[serde(default)]
    pub server_info: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

#[derive(Clone)]
struct CachedEntry {
    data: ServerCapabilities,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct CapabilitiesCache {
    entries: Arc<RwLock<HashMap<(String, String), CachedEntry>>>,
    ttl: Duration,
    executor: Arc<HttpExecutor>,
    stdio: StdioPool,
}

impl CapabilitiesCache {
    pub fn new(ttl: Duration, executor: Arc<HttpExecutor>, stdio: StdioPool) -> Self {
        Self {
            entries: Arc::new(RwLock::new(HashMap::new())),
            ttl: if ttl.is_zero() {
                Duration::from_secs(300)
            } else {
                ttl
            },
            executor,
            stdio,
        }
    }

    pub async fn get_or_fetch(&self, cfg: &MCPConfig) -> ServerCapabilities {
        let tenant = if cfg.tenant.trim().is_empty() {
            "default".to_string()
        } else {
            cfg.tenant.clone()
        };
        let key = (tenant, cfg.name.clone());
        let stale_fallback = {
            let guard = self.entries.read().await;
            if let Some(entry) = guard.get(&key) {
                if entry.expires_at > Instant::now() {
                    return entry.data.clone();
                }
                Some(entry.data.clone())
            } else {
                None
            }
        };
        let (caps, had_proxy_error) = self.probe_config_with_status(cfg).await;
        // Match `unla/internal/apiserver/handler/mcp.go:1239-1246`: keep serving stale cached
        // capabilities when refresh fails and yields empty capabilities.
        if had_proxy_error
            && caps.tools.is_empty()
            && caps.prompts.is_empty()
            && caps.resources.is_empty()
            && caps.resource_templates.is_empty()
            && let Some(stale) = stale_fallback
        {
            return stale;
        }
        self.entries.write().await.insert(
            key,
            CachedEntry {
                data: caps.clone(),
                expires_at: Instant::now() + self.ttl,
            },
        );
        caps
    }

    pub async fn invalidate(&self, tenant: &str, name: &str) {
        let t = if tenant.trim().is_empty() {
            "default"
        } else {
            tenant
        };
        self.entries
            .write()
            .await
            .remove(&(t.to_string(), name.to_string()));
    }

    pub async fn invalidate_all(&self) {
        self.entries.write().await.clear();
    }

    pub fn start_background_sync(&self, store: Arc<dyn ConfigStore>, interval: Duration) {
        let interval = if interval.is_zero() {
            Duration::from_secs(120)
        } else {
            interval
        };
        let cache = self.clone();
        tokio::spawn(async move {
            loop {
                if let Ok(configs) = store.list(None).await {
                    for cfg in &configs {
                        let tenant = if cfg.tenant.trim().is_empty() {
                            "default".to_string()
                        } else {
                            cfg.tenant.clone()
                        };
                        let (caps, had_proxy_error) = cache.probe_config_with_status(cfg).await;
                        let is_empty = caps.tools.is_empty()
                            && caps.prompts.is_empty()
                            && caps.resources.is_empty()
                            && caps.resource_templates.is_empty();
                        if !(had_proxy_error && is_empty) {
                            cache.entries.write().await.insert(
                                (tenant, cfg.name.clone()),
                                CachedEntry {
                                    data: caps,
                                    expires_at: Instant::now() + cache.ttl,
                                },
                            );
                        }
                    }
                }
                tokio::time::sleep(interval).await;
            }
        });
    }

    async fn probe_config_with_status(&self, cfg: &MCPConfig) -> (ServerCapabilities, bool) {
        let now = Utc::now().to_rfc3339();
        let mut had_proxy_error = false;
        let mut out = ServerCapabilities {
            last_synced: now.clone(),
            server_info: json!({
                "name": cfg.name,
                "version": env!("CARGO_PKG_VERSION"),
            }),
            instructions: cfg.servers.iter().find_map(|s| {
                s.instructions
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(ToOwned::to_owned)
            }),
            ..Default::default()
        };

        let allowed_set: HashSet<&str> = cfg
            .servers
            .iter()
            .flat_map(|s| s.allowed_tools.iter().map(String::as_str))
            .collect();

        for t in &cfg.tools {
            if !allowed_set.contains(t.name.as_str()) {
                continue;
            }
            if let Ok(mut v) = serde_json::to_value(t.to_tool_schema()) {
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("enabled".into(), Value::Bool(true));
                    obj.insert("lastSynced".into(), Value::String(now.clone()));
                }
                out.tools.push(v);
            }
        }
        for p in &cfg.prompts {
            if let Ok(mut v) = serde_json::to_value(p.to_prompt_schema()) {
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("lastSynced".into(), Value::String(now.clone()));
                }
                out.prompts.push(v);
            }
        }

        for ms in &cfg.mcp_servers {
            let key = format!(
                "cap:{}:{}:{}:{}",
                cfg.tenant,
                cfg.name,
                ms.name,
                ms.upstream_fingerprint()
            );
            let init_req = JsonRpcRequest {
                jsonrpc: "2.0".into(),
                id: Some(json!(1)),
                method: "initialize".into(),
                params: Some(json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "mcp-gateway", "version": env!("CARGO_PKG_VERSION") }
                })),
            };
            let upstream_inst = match self.call_upstream(ms, &key, &init_req).await {
                Ok(init_resp) => init_resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("instructions"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned),
                Err(_) => None,
            };
            if out.instructions.is_none() {
                let configured = ms
                    .instructions
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let append_mode = ms
                    .instructions_mode
                    .as_deref()
                    .is_some_and(|m| m.eq_ignore_ascii_case("append"));
                out.instructions = if configured.is_some() && !append_mode {
                    configured.map(ToOwned::to_owned)
                } else if append_mode {
                    match (upstream_inst, configured) {
                        (Some(up), Some(c)) => Some(format!("{up}\n\n{c}")),
                        (Some(up), None) => Some(up),
                        (None, Some(c)) => Some(c.to_string()),
                        (None, None) => None,
                    }
                } else {
                    upstream_inst
                };
            }

            match self
                .call_upstream(
                    ms,
                    &key,
                    &JsonRpcRequest {
                        jsonrpc: "2.0".into(),
                        id: Some(json!(2)),
                        method: "tools/list".into(),
                        params: Some(json!({})),
                    },
                )
                .await
            {
                Ok(resp) => {
                    if let Some(arr) = resp
                        .result
                        .as_ref()
                        .and_then(|r| r.get("tools"))
                        .and_then(Value::as_array)
                    {
                        let mut filtered_tools = arr.clone();
                        ms.apply_tools_list_policy(&mut filtered_tools);
                        for mut v in filtered_tools {
                            if let Some(obj) = v.as_object_mut() {
                                obj.entry("enabled").or_insert(Value::Bool(true));
                                obj.entry("lastSynced")
                                    .or_insert_with(|| Value::String(now.clone()));
                            }
                            out.tools.push(v);
                        }
                    }
                }
                Err(_) => {
                    had_proxy_error = true;
                }
            }

            if let Ok(resp) = self
                .call_upstream(
                    ms,
                    &key,
                    &JsonRpcRequest {
                        jsonrpc: "2.0".into(),
                        id: Some(json!(3)),
                        method: "prompts/list".into(),
                        params: Some(json!({})),
                    },
                )
                .await
                && let Some(arr) = resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("prompts"))
                    .and_then(Value::as_array)
            {
                for item in arr {
                    let mut v = item.clone();
                    if let Some(obj) = v.as_object_mut() {
                        obj.entry("lastSynced")
                            .or_insert_with(|| Value::String(now.clone()));
                    }
                    out.prompts.push(v);
                }
            }

            if let Ok(resp) = self
                .call_upstream(
                    ms,
                    &key,
                    &JsonRpcRequest {
                        jsonrpc: "2.0".into(),
                        id: Some(json!(4)),
                        method: "resources/list".into(),
                        params: Some(json!({})),
                    },
                )
                .await
                && let Some(arr) = resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("resources"))
                    .and_then(Value::as_array)
            {
                out.resources.extend(arr.iter().cloned());
            }

            if let Ok(resp) = self
                .call_upstream(
                    ms,
                    &key,
                    &JsonRpcRequest {
                        jsonrpc: "2.0".into(),
                        id: Some(json!(5)),
                        method: "resources/templates/list".into(),
                        params: Some(json!({})),
                    },
                )
                .await
                && let Some(arr) = resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("resourceTemplates"))
                    .and_then(Value::as_array)
            {
                out.resource_templates.extend(arr.iter().cloned());
            }
        }

        (out, had_proxy_error)
    }

    /// Performs a one-shot design-time probe against an unsaved/edited `MCPServerConfig`
    /// (`initialize` + `tools/list`), returning the raw upstream tool list and instructions
    /// without persisting sessions or applying gateway filters.
    pub async fn probe_mcp_server(&self, ms: &MCPServerConfig) -> Result<UpstreamProbeData, CoreError> {
        let uses_req = ms.uses_request_templates();
        let fut = async {
            if ms.server_type == "stdio" {
                self.stdio.probe_once(ms).await
            } else {
                self.executor.probe_mcp_upstream(ms).await
            }
        };
        let mut data = match tokio::time::timeout(Duration::from_secs(15), fut).await {
            Ok(Ok(d)) => d,
            Ok(Err(e)) => {
                if uses_req && matches!(e, CoreError::Upstream(_)) {
                    return Err(CoreError::Upstream(format!(
                        "{e} (note: configuration references .Request.* templates which are empty during design-time probe)"
                    )));
                }
                return Err(e);
            }
            Err(_) => {
                return Err(CoreError::Upstream("upstream probe timed out after 15s".into()));
            }
        };
        if uses_req {
            data.warnings.push(
                "Configuration references .Request.* templates which are empty during design-time probe."
                    .to_string(),
            );
        }
        Ok(data)
    }

    async fn call_upstream(
        &self,
        ms: &MCPServerConfig,
        key: &str,
        rpc: &JsonRpcRequest,
    ) -> Result<mcp_core::protocol::JsonRpcResponse, CoreError> {
        if ms.server_type == "stdio" {
            self.stdio.call(ms, rpc).await
        } else {
            let url = ms
                .url
                .as_deref()
                .ok_or_else(|| CoreError::BadRequest(format!("missing {} url", ms.server_type)))?;
            let opts = ProxyUpstreamOptions {
                server_config: Some(&ms.config),
                configured_headers: Some(&ms.headers),
                proxy: ms.proxy.as_ref(),
            };
            if ms.server_type == "sse" {
                self.executor
                    .proxy_mcp_sse_with_options(key, url, rpc, None, &opts)
                    .await
            } else {
                self.executor
                    .proxy_mcp_streamable_with_options(key, url, rpc, None, &opts)
                    .await
            }
        }
    }
}
