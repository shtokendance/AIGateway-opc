use std::collections::HashMap;
use std::sync::Arc;

use mcp_config::mcp::{
    CORSConfig, MCPConfig, MCPServerConfig, PromptConfig, RouterConfig, ServerConfig, ToolConfig,
};
use tokio::sync::watch;

/// Compiled read-only gateway routing state built from active `MCPConfig`s.
#[derive(Debug, Clone, Default)]
pub struct StateSnapshot {
    pub routes: HashMap<String, ResolvedEndpoint>,
}

#[derive(Debug, Clone)]
pub enum EndpointTarget {
    RestServer {
        server: ServerConfig,
        tools: HashMap<String, ToolConfig>,
        tool_order: Vec<String>,
        prompts: HashMap<String, PromptConfig>,
    },
    ProxyServer(MCPServerConfig),
}

#[derive(Debug, Clone)]
pub struct ResolvedEndpoint {
    pub prefix: String,
    pub sse_prefix: Option<String>,
    pub tenant: String,
    pub config_name: String,
    pub cors: Option<CORSConfig>,
    pub auth_mode: Option<String>,
    pub target: EndpointTarget,
}

impl StateSnapshot {
    pub fn build(configs: &[MCPConfig]) -> Self {
        let mut routes = HashMap::new();
        for cfg in configs {
            if cfg.deleted_at.is_some() {
                continue;
            }
            let server_map: HashMap<&str, &ServerConfig> =
                cfg.servers.iter().map(|s| (s.name.as_str(), s)).collect();
            let proxy_map: HashMap<&str, &MCPServerConfig> =
                cfg.mcp_servers.iter().map(|m| (m.name.as_str(), m)).collect();
            let all_tools: HashMap<&str, &ToolConfig> =
                cfg.tools.iter().map(|t| (t.name.as_str(), t)).collect();
            let prompts: HashMap<String, PromptConfig> =
                cfg.prompts.iter().map(|p| (p.name.clone(), p.clone())).collect();

            for router in &cfg.routers {
                let prefix = normalize_prefix(&router.prefix);
                let sse_prefix = router
                    .sse_prefix
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.trim_end_matches('/').to_string());
                if let Some(srv) = server_map.get(router.server.as_str()) {
                    let mut tools = HashMap::new();
                    let mut tool_order = Vec::new();
                    // Strictly match `unla/internal/core/state/state.go:105-115`:
                    // only expose tools explicitly listed in `server.allowedTools`.
                    for name in &srv.allowed_tools {
                        if let Some(t) = all_tools.get(name.as_str()) {
                            tools.insert(t.name.clone(), (*t).clone());
                            tool_order.push(t.name.clone());
                        }
                    }
                    let ep = ResolvedEndpoint {
                        prefix: prefix.clone(),
                        sse_prefix,
                        tenant: cfg.tenant.clone(),
                        config_name: cfg.name.clone(),
                        cors: router.cors.clone(),
                        auth_mode: router.auth.as_ref().map(|a| a.mode.clone()),
                        target: EndpointTarget::RestServer {
                            server: (*srv).clone(),
                            tools,
                            tool_order,
                            prompts: prompts.clone(),
                        },
                    };
                    routes.insert(prefix, ep);
                } else if let Some(ms) = proxy_map.get(router.server.as_str()) {
                    let ep = ResolvedEndpoint {
                        prefix: prefix.clone(),
                        sse_prefix,
                        tenant: cfg.tenant.clone(),
                        config_name: cfg.name.clone(),
                        cors: router.cors.clone(),
                        auth_mode: router.auth.as_ref().map(|a| a.mode.clone()),
                        target: EndpointTarget::ProxyServer((*ms).clone()),
                    };
                    routes.insert(prefix, ep);
                }
            }
        }
        Self { routes }
    }

    pub fn match_prefix<'a>(&'a self, path: &'a str) -> Option<(&'a ResolvedEndpoint, &'a str)> {
        let mut best: Option<(usize, &'a ResolvedEndpoint, &'a str)> = None;
        for (prefix, ep) in &self.routes {
            if let Some(rest) = path.strip_prefix(prefix)
                && (rest.is_empty() || rest.starts_with('/'))
            {
                let replace = best.is_none_or(|(prev_len, _, _)| prefix.len() > prev_len);
                if replace {
                    best = Some((prefix.len(), ep, rest));
                }
            }
        }
        best.map(|(_, ep, rest)| (ep, rest))
    }
}

/// Hot-reloadable state handle backed by `tokio::sync::watch`.
#[derive(Clone)]
pub struct HotState {
    tx: watch::Sender<Arc<StateSnapshot>>,
    rx: watch::Receiver<Arc<StateSnapshot>>,
}

impl Default for HotState {
    fn default() -> Self {
        Self::new(StateSnapshot::default())
    }
}

impl HotState {
    pub fn new(initial: StateSnapshot) -> Self {
        let (tx, rx) = watch::channel(Arc::new(initial));
        Self { tx, rx }
    }

    pub fn snapshot(&self) -> Arc<StateSnapshot> {
        self.rx.borrow().clone()
    }

    pub fn reload(&self, configs: &[MCPConfig]) {
        let next = Arc::new(StateSnapshot::build(configs));
        if let Err(err) = self.tx.send(next) {
            tracing::trace!(error = %err, "no active hot-state subscribers during reload");
        }
    }
}

pub fn normalize_prefix(p: &str) -> String {
    let trimmed = p.trim_end_matches('/');
    if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

pub fn router_prefix_key(r: &RouterConfig) -> String {
    normalize_prefix(&r.prefix)
}
