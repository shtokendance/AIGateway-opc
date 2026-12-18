use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use mcp_config::mcp::{MCPConfig, MCPServerConfig};
use mcp_template::context::RequestWrapper;
use mcp_template::{TemplateContext, render_template};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Mutex, RwLock};

use crate::error::CoreError;
use crate::protocol::{JsonRpcRequest, JsonRpcResponse, PROTOCOL_VERSION, UpstreamProbeData};

struct StdioProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    init_result: Option<Value>,
}

/// Manages pooled STDIO MCP child processes (`onDemand` / `onStart` / `preinstalled`)
/// with automatic MCP `initialize` + `notifications/initialized` handshake and
/// request-scoped template env expansion.
#[derive(Clone, Default)]
pub struct StdioPool {
    procs: Arc<RwLock<HashMap<String, Arc<Mutex<StdioProcess>>>>>,
}

impl StdioPool {
    pub fn new() -> Self {
        Self::default()
    }

    fn key_for(cfg: &MCPServerConfig) -> String {
        let env_sig: Vec<String> = cfg.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        let cfg_sig: Vec<String> = cfg.config.iter().map(|(k, v)| format!("{k}={v}")).collect();
        format!(
            "{}:{}|args={:?}|cfg={}|env={}",
            cfg.name,
            cfg.command.as_deref().unwrap_or(""),
            cfg.args,
            cfg_sig.join(";"),
            env_sig.join(";")
        )
    }

    fn is_ephemeral(cfg: &MCPServerConfig) -> bool {
        cfg.policy.eq_ignore_ascii_case("onDemand")
            || cfg.env.values().any(|v| v.contains(".Request"))
            || cfg.config.values().any(|v| v.contains(".Request"))
            || cfg.args.iter().any(|a| a.contains(".Request"))
    }

    /// Pre-spawns STDIO servers configured with `policy: onStart`, stops removed/changed
    /// pooled processes on hot reload, and verifies `preinstalled: true` servers.
    pub async fn prestart(&self, configs: &[MCPConfig]) {
        let mut desired_keys = std::collections::HashSet::new();
        for cfg in configs {
            if cfg.deleted_at.is_some() {
                continue;
            }
            for ms in &cfg.mcp_servers {
                if ms.server_type == "stdio" && !Self::is_ephemeral(ms) {
                    desired_keys.insert(Self::key_for(ms));
                }
            }
        }

        // Stop and remove pooled processes whose configs were deleted or modified.
        let stale: Vec<Arc<Mutex<StdioProcess>>> = {
            let mut guard = self.procs.write().await;
            let stale_keys: Vec<String> = guard
                .keys()
                .filter(|k| !desired_keys.contains(*k))
                .cloned()
                .collect();
            stale_keys.into_iter().filter_map(|k| guard.remove(&k)).collect()
        };
        for p in stale {
            let mut proc = p.lock().await;
            let _ = proc.child.kill().await;
        }

        for cfg in configs {
            if cfg.deleted_at.is_some() {
                continue;
            }
            for ms in &cfg.mcp_servers {
                if ms.server_type != "stdio" {
                    continue;
                }
                if ms.policy.eq_ignore_ascii_case("onStart") && !Self::is_ephemeral(ms) {
                    let key = Self::key_for(ms);
                    if self.procs.read().await.contains_key(&key) {
                        continue;
                    }
                    match spawn_and_init_stdio(ms, None, true).await {
                        Ok(proc) => {
                            self.procs
                                .write()
                                .await
                                .entry(key)
                                .or_insert_with(|| Arc::new(Mutex::new(proc)));
                        }
                        Err(e) => {
                            tracing::warn!(server = %ms.name, error = %e, "failed to prestart stdio server");
                        }
                    }
                } else if ms.preinstalled {
                    match spawn_and_init_stdio(ms, None, true).await {
                        Ok(mut proc) => {
                            let _ = proc.child.kill().await;
                        }
                        Err(e) => {
                            tracing::warn!(server = %ms.name, error = %e, "preinstalled stdio check failed");
                        }
                    }
                }
            }
        }
    }

    pub async fn shutdown_all(&self) {
        let procs: Vec<_> = self.procs.write().await.drain().map(|(_, v)| v).collect();
        for p in procs {
            let mut guard = p.lock().await;
            let _ = guard.child.kill().await;
        }
    }

    pub async fn call(
        &self,
        cfg: &MCPServerConfig,
        rpc: &JsonRpcRequest,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.call_with_request(cfg, rpc, None).await
    }

    pub async fn call_with_request(
        &self,
        cfg: &MCPServerConfig,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
    ) -> Result<JsonRpcResponse, CoreError> {
        if Self::is_ephemeral(cfg) {
            let mut proc = spawn_and_init_stdio(cfg, incoming_req, true).await?;
            let res = if rpc.method == "initialize" {
                if let Some(cached) = proc.init_result.clone() {
                    Ok(JsonRpcResponse::ok(rpc.id.clone(), cached))
                } else {
                    send_and_read(&mut proc, rpc).await
                }
            } else {
                send_and_read(&mut proc, rpc).await
            };
            let _ = proc.child.kill().await;
            return res;
        }

        let key = Self::key_for(cfg);
        let proc_lock = {
            let guard = self.procs.read().await;
            guard.get(&key).cloned()
        };

        let proc_lock = match proc_lock {
            Some(p) => p,
            None => {
                let spawned = Arc::new(Mutex::new(spawn_and_init_stdio(cfg, incoming_req, true).await?));
                let mut guard = self.procs.write().await;
                guard.entry(key.clone()).or_insert(spawned).clone()
            }
        };

        let mut proc = proc_lock.lock().await;
        if rpc.method == "initialize"
            && let Some(cached) = proc.init_result.clone()
        {
            return Ok(JsonRpcResponse::ok(rpc.id.clone(), cached));
        }
        match send_and_read(&mut proc, rpc).await {
            Ok(resp) => Ok(resp),
            Err(e) => {
                self.procs.write().await.remove(&key);
                let _ = proc.child.kill().await;
                Err(e)
            }
        }
    }

    /// Reads upstream `initialize.result.instructions` for a STDIO server (best-effort;
    /// reuses pooled process when `onStart` / non-ephemeral, or cleans up ephemeral process).
    pub async fn upstream_init_instructions(
        &self,
        cfg: &MCPServerConfig,
        incoming_req: Option<&RequestWrapper>,
    ) -> Result<Option<String>, CoreError> {
        if Self::is_ephemeral(cfg) {
            let mut proc = spawn_and_init_stdio(cfg, incoming_req, true).await?;
            let inst = extract_init_instructions(proc.init_result.as_ref());
            let _ = proc.child.kill().await;
            return Ok(inst);
        }

        let key = Self::key_for(cfg);
        let proc_lock = {
            let guard = self.procs.read().await;
            guard.get(&key).cloned()
        };
        let proc_lock = match proc_lock {
            Some(p) => p,
            None => {
                let spawned = Arc::new(Mutex::new(spawn_and_init_stdio(cfg, incoming_req, true).await?));
                let mut guard = self.procs.write().await;
                guard.entry(key.clone()).or_insert(spawned).clone()
            }
        };
        let proc = proc_lock.lock().await;
        Ok(extract_init_instructions(proc.init_result.as_ref()))
    }

    /// Spawns a fresh isolated STDIO process, executes `initialize` + `tools/list`,
    /// terminates the child process immediately, and returns raw upstream metadata/tools.
    pub async fn probe_once(&self, cfg: &MCPServerConfig) -> Result<UpstreamProbeData, CoreError> {
        let mut proc = spawn_and_init_stdio(cfg, None, false).await?;
        let upstream_instructions = extract_init_instructions(proc.init_result.as_ref());
        let server_info = proc
            .init_result
            .as_ref()
            .and_then(|r| r.get("serverInfo"))
            .cloned();

        let tools_req = JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: Some(json!("__gateway_probe_tools__")),
            method: "tools/list".into(),
            params: Some(json!({})),
        };
        let res = send_and_read(&mut proc, &tools_req).await;
        let _ = proc.child.kill().await;
        let resp = res?;
        if let Some(err) = resp.error {
            return Err(CoreError::Upstream(format!(
                "stdio tools/list failed: {} ({})",
                err.message, err.code
            )));
        }
        let tools = resp
            .result
            .as_ref()
            .and_then(|r| r.get("tools"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        Ok(UpstreamProbeData {
            tools,
            upstream_instructions,
            server_info,
            warnings: Vec::new(),
        })
    }
}

fn extract_init_instructions(init_result: Option<&Value>) -> Option<String> {
    init_result?
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

async fn write_json_line<T: serde::Serialize>(proc: &mut StdioProcess, payload: &T) -> Result<(), CoreError> {
    let mut line = serde_json::to_string(payload)
        .map_err(|e| CoreError::Internal(format!("serialize stdio rpc: {e}")))?;
    line.push('\n');
    proc.stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| CoreError::Upstream(format!("stdio write failed: {e}")))?;
    proc.stdin
        .flush()
        .await
        .map_err(|e| CoreError::Upstream(format!("stdio flush failed: {e}")))?;
    Ok(())
}

async fn send_and_read(proc: &mut StdioProcess, rpc: &JsonRpcRequest) -> Result<JsonRpcResponse, CoreError> {
    write_json_line(proc, rpc).await?;

    // Skip stray non-JSON stdout lines or notifications until the matching JSON-RPC response arrives.
    for _ in 0..64 {
        let mut resp_line = String::new();
        let n = tokio::time::timeout(Duration::from_secs(60), proc.stdout.read_line(&mut resp_line))
            .await
            .map_err(|_| CoreError::Upstream("stdio response timed out".into()))?
            .map_err(|e| CoreError::Upstream(format!("stdio read failed: {e}")))?;
        if n == 0 {
            return Err(CoreError::Upstream("stdio child process closed stdout".into()));
        }
        let trimmed = resp_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(parsed) = serde_json::from_str::<JsonRpcResponse>(trimmed) {
            let id_matches = match &rpc.id {
                Some(_) => parsed.id == rpc.id,
                None => true,
            };
            if id_matches {
                return Ok(parsed);
            }
        }
    }

    Err(CoreError::Upstream(
        "no matching json-rpc response received from stdio child".into(),
    ))
}

async fn spawn_and_init_stdio(
    cfg: &MCPServerConfig,
    incoming_req: Option<&RequestWrapper>,
    resolve_templates: bool,
) -> Result<StdioProcess, CoreError> {
    let mut proc = spawn_stdio(cfg, incoming_req, resolve_templates)?;
    let init_req = JsonRpcRequest {
        jsonrpc: "2.0".into(),
        id: Some(json!("__gateway_init__")),
        method: "initialize".into(),
        params: Some(json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": "mcp-gateway",
                "version": env!("CARGO_PKG_VERSION")
            }
        })),
    };
    match send_and_read(&mut proc, &init_req).await {
        Ok(resp) => {
            if let Some(err) = resp.error {
                let _ = proc.child.kill().await;
                return Err(CoreError::Upstream(format!(
                    "stdio initialize failed: {} ({})",
                    err.message, err.code
                )));
            }
            proc.init_result = resp.result;
            let notif = JsonRpcRequest {
                jsonrpc: "2.0".into(),
                id: None,
                method: "notifications/initialized".into(),
                params: None,
            };
            let _ = write_json_line(&mut proc, &notif).await;
            Ok(proc)
        }
        Err(e) => {
            let _ = proc.child.kill().await;
            Err(e)
        }
    }
}

fn spawn_stdio(
    cfg: &MCPServerConfig,
    incoming_req: Option<&RequestWrapper>,
    resolve_templates: bool,
) -> Result<StdioProcess, CoreError> {
    let cmd_name = cfg
        .command
        .as_deref()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::BadRequest(format!("stdio server '{}' missing command", cfg.name)))?;

    let mut ctx = TemplateContext::new();
    if let Some(req) = incoming_req {
        ctx.request = req.clone();
    }
    if resolve_templates && !cfg.config.is_empty() {
        let mut rendered_cfg = std::collections::BTreeMap::new();
        for (k, v) in &cfg.config {
            rendered_cfg.insert(k.clone(), render_template(v, &ctx)?);
        }
        ctx.config = rendered_cfg;
    }

    let mut rendered_args = Vec::with_capacity(cfg.args.len());
    for arg in &cfg.args {
        rendered_args.push(if resolve_templates { render_template(arg, &ctx)? } else { arg.clone() });
    }

    let mut cmd = Command::new(cmd_name);
    cmd.args(&rendered_args)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    for (k, v) in &cfg.env {
        let rendered = if resolve_templates { render_template(v, &ctx)? } else { v.clone() };
        cmd.env(k, rendered);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| CoreError::Upstream(format!("failed spawning stdio '{cmd_name}': {e}")))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| CoreError::Internal("missing child stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::Internal("missing child stdout".into()))?;

    Ok(StdioProcess {
        child,
        stdin,
        stdout: BufReader::new(stdout),
        init_result: None,
    })
}
