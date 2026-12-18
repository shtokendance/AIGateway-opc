use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use mcp_config::app::{ForwardConfig, TraceCaptureConfig};
use mcp_config::mcp::{MCPServerConfig, ProxyConfig, ServerConfig, ToolConfig};
use mcp_template::context::{
    RequestWrapper, canonical_header_key, normalize_json_string_values, preprocess_response_data,
};
use mcp_template::{TemplateContext, render_template};
use opentelemetry::propagation::Injector;
use opentelemetry::trace::TraceContextExt as _;
use reqwest::Method;
use reqwest::header::{ACCEPT, CONTENT_ENCODING, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, RwLock, oneshot};
use tracing_opentelemetry::OpenTelemetrySpanExt;
use url::Url;

struct ReqwestHeaderInjector<'a>(&'a mut HeaderMap);

impl Injector for ReqwestHeaderInjector<'_> {
    fn set(&mut self, key: &str, value: String) {
        if let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(key.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            self.0.insert(hn, hv);
        }
    }
}

use crate::acl::InternalNetworkAcl;
use crate::error::CoreError;
use crate::protocol::{
    CallToolResult, ContentItem, JsonRpcRequest, JsonRpcResponse, PROTOCOL_VERSION, UpstreamProbeData,
};

/// Optional per-upstream configuration overrides passed when proxying SSE or Streamable HTTP MCP servers.
#[derive(Debug, Clone, Default)]
pub struct ProxyUpstreamOptions<'a> {
    pub server_config: Option<&'a BTreeMap<String, String>>,
    pub configured_headers: Option<&'a BTreeMap<String, String>>,
    pub proxy: Option<&'a ProxyConfig>,
}

struct SseUpstreamConn {
    post_url: String,
    rpc_client: reqwest::Client,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<JsonRpcResponse>>>>,
    alive: Arc<std::sync::atomic::AtomicBool>,
    init_result: Option<Value>,
    abort_handle: tokio::task::AbortHandle,
}

impl Drop for SseUpstreamConn {
    fn drop(&mut self) {
        self.abort_handle.abort();
    }
}

#[derive(Clone, Default)]
struct UpstreamStreamableSession {
    session_id: Option<String>,
    init_result: Option<Value>,
    initialized: bool,
}

/// Shared outbound HTTP client modeled on `h5i-ai-gateway` (rustls, HTTP/1.1 + HTTP/2, connection pooling).
#[derive(Clone)]
pub struct HttpExecutor {
    client: reqwest::Client,
    sse_client: reqwest::Client,
    acl: InternalNetworkAcl,
    forward: ForwardConfig,
    trace_capture: TraceCaptureConfig,
    proxy_clients: Arc<RwLock<HashMap<String, reqwest::Client>>>,
    sse_proxy_clients: Arc<RwLock<HashMap<String, reqwest::Client>>>,
    streamable_sessions: Arc<RwLock<HashMap<String, UpstreamStreamableSession>>>,
    streamable_init_lock: Arc<Mutex<()>>,
    sse_upstreams: Arc<Mutex<HashMap<String, Arc<SseUpstreamConn>>>>,
}

impl HttpExecutor {
    pub fn new(acl: InternalNetworkAcl) -> Result<Self, CoreError> {
        Self::with_options(acl, ForwardConfig::default(), TraceCaptureConfig::default())
    }

    pub fn with_forward(acl: InternalNetworkAcl, forward: ForwardConfig) -> Result<Self, CoreError> {
        Self::with_options(acl, forward, TraceCaptureConfig::default())
    }

    pub fn with_options(
        acl: InternalNetworkAcl,
        forward: ForwardConfig,
        trace_capture: TraceCaptureConfig,
    ) -> Result<Self, CoreError> {
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")));
        if acl.enabled {
            builder = builder.redirect(reqwest::redirect::Policy::none());
        }
        let client = builder
            .build()
            .map_err(|e| CoreError::Internal(format!("failed to build reqwest client: {e}")))?;
        let mut sse_builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(90))
            .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")));
        if acl.enabled {
            sse_builder = sse_builder.redirect(reqwest::redirect::Policy::none());
        }
        let sse_client = sse_builder
            .build()
            .map_err(|e| CoreError::Internal(format!("failed to build sse reqwest client: {e}")))?;
        Ok(Self {
            client,
            sse_client,
            acl,
            forward,
            trace_capture,
            proxy_clients: Arc::new(RwLock::new(HashMap::new())),
            sse_proxy_clients: Arc::new(RwLock::new(HashMap::new())),
            streamable_sessions: Arc::new(RwLock::new(HashMap::new())),
            streamable_init_lock: Arc::new(Mutex::new(())),
            sse_upstreams: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    async fn client_for_upstream(
        &self,
        target_url: &str,
        proxy: Option<&ProxyConfig>,
        streaming: bool,
    ) -> Result<reqwest::Client, CoreError> {
        if let Some(p) = proxy {
            let scheme = {
                let trimmed = p.proxy_type.trim();
                if trimmed.is_empty() { "http" } else { trimmed }
            };
            let proxy_url = format!("{scheme}://{}:{}", p.host.trim(), p.port);
            self.acl.check_url_async(&proxy_url).await?;
            self.acl.check_url(target_url)?;
            if self.acl.enabled {
                match self.acl.resolve_and_check_async(target_url).await {
                    Ok(_) => {}
                    Err(CoreError::ForbiddenAcl(msg)) => return Err(CoreError::ForbiddenAcl(msg)),
                    Err(CoreError::BadRequest(msg)) => return Err(CoreError::BadRequest(msg)),
                    Err(CoreError::Upstream(_)) => {
                        // Proxy-only target hostnames may only resolve on the proxy side.
                    }
                    Err(e) => return Err(e),
                }
            }
            let cache = if streaming {
                &self.sse_proxy_clients
            } else {
                &self.proxy_clients
            };
            {
                let guard = cache.read().await;
                if let Some(c) = guard.get(&proxy_url) {
                    return Ok(c.clone());
                }
            }
            let rp = reqwest::Proxy::all(&proxy_url)
                .map_err(|e| CoreError::BadRequest(format!("invalid proxy '{proxy_url}': {e}")))?;
            let mut b = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .pool_idle_timeout(Duration::from_secs(90))
                .proxy(rp)
                .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")));
            if !streaming {
                b = b.timeout(Duration::from_secs(60));
            }
            if self.acl.enabled {
                b = b.redirect(reqwest::redirect::Policy::none());
            }
            let built = b
                .build()
                .map_err(|e| CoreError::Internal(format!("failed to build proxy client: {e}")))?;
            cache.write().await.insert(proxy_url, built.clone());
            return Ok(built);
        }

        let pinned_dns = self.acl.resolve_and_check_async(target_url).await?;
        if let Some((host, addr)) = pinned_dns {
            let mut b = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .redirect(reqwest::redirect::Policy::none())
                .resolve(&host, addr)
                .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")));
            if !streaming {
                b = b.timeout(Duration::from_secs(60));
            }
            return b
                .build()
                .map_err(|e| CoreError::Internal(format!("failed to build dns-pinned client: {e}")));
        }

        Ok(if streaming {
            self.sse_client.clone()
        } else {
            self.client.clone()
        })
    }

    async fn client_for_tool(
        &self,
        proxy: Option<&ProxyConfig>,
        pinned_dns: Option<&(String, std::net::SocketAddr)>,
    ) -> Result<reqwest::Client, CoreError> {
        if let Some(p) = proxy {
            let scheme = if p.proxy_type.is_empty() {
                "http"
            } else {
                p.proxy_type.as_str()
            };
            let proxy_url = format!("{scheme}://{}:{}", p.host, p.port);
            {
                let guard = self.proxy_clients.read().await;
                if let Some(c) = guard.get(&proxy_url) {
                    return Ok(c.clone());
                }
            }
            let rp = reqwest::Proxy::all(&proxy_url)
                .map_err(|e| CoreError::BadRequest(format!("invalid proxy '{proxy_url}': {e}")))?;
            let mut b = reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(60))
                .proxy(rp)
                .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")));
            if self.acl.enabled {
                b = b.redirect(reqwest::redirect::Policy::none());
            }
            let built = b
                .build()
                .map_err(|e| CoreError::Internal(format!("failed to build proxy client: {e}")))?;
            self.proxy_clients.write().await.insert(proxy_url, built.clone());
            return Ok(built);
        }
        // Pin DNS resolution to the ACL-validated IP to close the DNS-rebinding TOCTOU window (`tool.go:309-320`).
        if let Some((host, addr)) = pinned_dns {
            return reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .resolve(host, *addr)
                .user_agent(concat!("bl-mcp-gateway/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|e| CoreError::Internal(format!("failed to build dns-pinned client: {e}")));
        }
        Ok(self.client.clone())
    }

    /// Checks whether an incoming request header should be ignored during forwarding,
    /// matching `unla/internal/core/tool.go:135-154` 1:1.
    /// When `forward.enabled` is false, returns `false` (backward compatibility: forward all app headers).
    /// When `forward.enabled` is true, `allow_headers` takes exclusive precedence over `ignore_headers`.
    pub fn should_ignore_header(&self, name: &str) -> bool {
        if !self.forward.enabled {
            return false;
        }
        let cmp = |list: &str, needle: &str| -> bool {
            list.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .any(|item| {
                    if self.forward.header.case_insensitive {
                        item.eq_ignore_ascii_case(needle)
                    } else {
                        item == needle
                    }
                })
        };
        if !self.forward.header.allow_headers.trim().is_empty() {
            return !cmp(&self.forward.header.allow_headers, name);
        }
        cmp(&self.forward.header.ignore_headers, name)
    }

    pub async fn execute_rest_tool(
        &self,
        server: &ServerConfig,
        tool: &ToolConfig,
        arguments: Map<String, Value>,
        mut incoming_req: RequestWrapper,
    ) -> Result<CallToolResult, CoreError> {
        let mut ctx = TemplateContext::new();
        ctx.args = apply_arg_defaults(tool, arguments);
        if self.forward.enabled && !self.forward.mcp_arg.key_for_header.is_empty() {
            let key = &self.forward.mcp_arg.key_for_header;
            if let Some(raw_val) = ctx.args.remove(key) {
                let header_map_opt = match raw_val {
                    Value::Object(map) => Some(map),
                    Value::String(s) => serde_json::from_str::<Map<String, Value>>(&s).ok(),
                    _ => None,
                };
                if let Some(map) = header_map_opt {
                    for (hk, hv) in map {
                        let canonical = canonical_header_key(&hk);
                        if self.forward.header.override_existing
                            || !incoming_req.headers.contains_key(&canonical)
                        {
                            incoming_req.headers.insert(canonical, scalar_to_str(&hv));
                        }
                    }
                }
            }
        }
        normalize_json_string_values(&mut ctx.args);
        ctx.request = incoming_req.clone();

        // Render server config templates first (e.g., `Bearer {{ env "AUTH_TOKEN" }}`).
        let mut rendered_cfg = BTreeMap::new();
        for (k, v) in &server.config {
            rendered_cfg.insert(k.clone(), render_template(v, &ctx)?);
        }
        ctx.config = rendered_cfg;

        // Escape `path`-positioned arguments before rendering endpoint template.
        let mut endpoint_ctx = ctx.clone();
        for arg in &tool.args {
            if arg.position.eq_ignore_ascii_case("path")
                && let Some(val) = endpoint_ctx.args.get(&arg.name)
            {
                let escaped = percent_encode_path_segment(&scalar_to_str(val));
                endpoint_ctx.args.insert(arg.name.clone(), Value::String(escaped));
            }
        }

        let endpoint_raw = render_template(&tool.endpoint, &endpoint_ctx)?;
        let pinned_dns = self.acl.resolve_and_check_async(&endpoint_raw).await?;
        let mut target_url = Url::parse(&endpoint_raw)
            .map_err(|e| CoreError::BadRequest(format!("invalid tool endpoint: {e}")))?;

        // Inject query-positioned arguments (skip empty/null values matching `tool.go:220-230`).
        {
            let mut pairs = target_url.query_pairs_mut();
            for arg in &tool.args {
                if arg.position.eq_ignore_ascii_case("query")
                    && let Some(val) = ctx.args.get(&arg.name)
                    && !val.is_null()
                {
                    let s = scalar_to_str(val);
                    if !s.is_empty() {
                        pairs.append_pair(&arg.name, &s);
                    }
                }
            }
        }

        // Match `unla/internal/core/tool.go:197-212`:
        // 1. Transfer non-ignored incoming request headers first (skipping transport hop-by-hop headers).
        // 2. Apply `tool.headers` templates ON TOP so tool config headers always override incoming headers.
        // 3. Apply `header`-positioned args ON TOP (`processArguments` runs after `prepareRequest`).
        let mut headers = HeaderMap::new();
        for (k, v) in &incoming_req.headers {
            if !is_transport_hop_by_hop_header(k)
                && !self.should_ignore_header(k)
                && let (Ok(hn), Ok(hv)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v))
            {
                headers.insert(hn, hv);
            }
        }
        for (k, v) in &tool.headers {
            let rendered_val = render_template(v, &ctx)?;
            if let Ok(hn) = HeaderName::from_bytes(k.as_bytes()) {
                // Always strip any client-supplied copy of a configured header first
                // so forged headers cannot leak through when a `.Request.Claims.*` template renders empty.
                headers.remove(&hn);
                if !rendered_val.is_empty()
                    && let Ok(hv) = HeaderValue::from_str(&rendered_val)
                {
                    headers.insert(hn, hv);
                }
            }
        }
        for arg in &tool.args {
            if arg.position.eq_ignore_ascii_case("header")
                && let Some(val) = ctx.args.get(&arg.name)
                && !val.is_null()
            {
                let s = scalar_to_str(val);
                if !s.is_empty()
                    && let (Ok(hn), Ok(hv)) = (
                        HeaderName::from_bytes(arg.name.as_bytes()),
                        HeaderValue::from_str(&s),
                    )
                {
                    headers.insert(hn, hv);
                }
            }
        }

        let method = Method::from_bytes(tool.method.to_uppercase().as_bytes())
            .map_err(|e| CoreError::BadRequest(format!("invalid HTTP method: {e}")))?;

        let tool_span = tracing::info_span!(
            "mcp.http_tool.execute",
            mcp.tool = %tool.name,
            http.method = %method,
            http.status_code = tracing::field::Empty,
            http.response.content_type = tracing::field::Empty,
            http.response.size = tracing::field::Empty,
            http.response.error_preview = tracing::field::Empty,
            http.response.body = tracing::field::Empty,
            downstream.request.body = tracing::field::Empty,
        );
        let _entered = tool_span.enter();

        // Inject W3C trace context (`traceparent` / `tracestate`) into downstream request headers
        // matching `unla/internal/core/tool.go:324` (`otelhttp.NewTransport`).
        {
            let span_cx = tool_span.context();
            let cx = if span_cx.span().span_context().is_valid() {
                span_cx
            } else {
                opentelemetry::Context::current()
            };
            opentelemetry::global::get_text_map_propagator(|prop| {
                prop.inject_context(&cx, &mut ReqwestHeaderInjector(&mut headers));
            });
        }

        let client = self
            .client_for_tool(tool.proxy.as_ref(), pinned_dns.as_ref())
            .await?;
        let orig_origin = target_url.origin();
        let redirect_headers = headers.clone();
        let mut req_builder = client.request(method.clone(), target_url).headers(headers);

        let form_args: Vec<_> = tool
            .args
            .iter()
            .filter(|a| a.position.eq_ignore_ascii_case("form-data"))
            .collect();

        let mut rendered_req_body = String::new();
        if !form_args.is_empty() {
            let mut form = reqwest::multipart::Form::new();
            let mut has_fields = false;
            for arg in form_args {
                if let Some(val) = ctx.args.get(&arg.name)
                    && !val.is_null()
                {
                    let s = scalar_to_str(val);
                    if !s.is_empty() {
                        form = form.text(arg.name.clone(), s);
                        has_fields = true;
                    }
                }
            }
            if has_fields {
                req_builder = req_builder.multipart(form);
            }
        } else if !tool.request_body.is_empty() {
            rendered_req_body = render_template(&tool.request_body, &ctx)?;
            req_builder = req_builder.body(rendered_req_body.clone());
        } else if method == Method::POST || method == Method::PUT || method == Method::PATCH {
            let body_args: Map<String, Value> = tool
                .args
                .iter()
                .filter(|a| a.position.eq_ignore_ascii_case("body"))
                .filter_map(|a| ctx.args.get(&a.name).map(|v| (a.name.clone(), v.clone())))
                .collect();
            if !body_args.is_empty() {
                rendered_req_body = serde_json::to_string(&body_args).unwrap_or_default();
                req_builder = req_builder.json(&body_args);
            }
        }

        // Trace capture: downstream_request (aligned with `unla/internal/core/tool.go:400-421`)
        if self.trace_capture.downstream_request.enabled {
            let max_field = self.trace_capture.downstream_request.max_field_length;
            for (k, tmpl) in &self.trace_capture.downstream_request.include_fields {
                if let Ok(val) = render_template(tmpl, &ctx) {
                    let preview = truncate_utf8(&val, max_field);
                    tracing::info!(
                        target: "mcp_gateway::trace_capture",
                        field = %format!("downstream.arg.{k}"),
                        value = %preview,
                        "captured downstream request field"
                    );
                }
            }
            if self.trace_capture.downstream_request.body_enabled && !rendered_req_body.is_empty() {
                let b_max = self.trace_capture.downstream_request.body_max_length;
                let preview = truncate_utf8(&rendered_req_body, b_max);
                tool_span.record("downstream.request.body", preview.as_str());
            }
        }
        drop(_entered);

        let mut resp = req_builder
            .send()
            .await
            .map_err(|e| CoreError::Upstream(format!("request failed: {e}")))?;

        if self.acl.enabled {
            let mut hops = 0u8;
            let mut cur_origin = orig_origin;
            let mut cur_headers = redirect_headers;
            while resp.status().is_redirection() {
                hops += 1;
                if hops > 10 {
                    return Err(CoreError::Upstream("stopped after 10 redirects".into()));
                }
                let status_code = resp.status().as_u16();
                let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                else {
                    break;
                };
                let next_url = resp
                    .url()
                    .join(loc)
                    .map_err(|e| CoreError::Upstream(format!("invalid redirect url: {e}")))?;
                let next_pinned = self.acl.resolve_and_check_async(next_url.as_str()).await?;
                let next_origin = next_url.origin();
                if next_origin != cur_origin {
                    cur_headers.remove(reqwest::header::AUTHORIZATION);
                    cur_headers.remove(reqwest::header::COOKIE);
                }
                cur_origin = next_origin;
                let hop_client = self
                    .client_for_tool(tool.proxy.as_ref(), next_pinned.as_ref())
                    .await?;
                // Preserve method & body on 307/308 per RFC 9110; switch to GET on 301/302/303.
                let hop_req = if matches!(status_code, 307 | 308) {
                    let mut rb = hop_client
                        .request(method.clone(), next_url)
                        .headers(cur_headers.clone());
                    if !rendered_req_body.is_empty() {
                        rb = rb.body(rendered_req_body.clone());
                    }
                    rb
                } else {
                    hop_client.get(next_url).headers(cur_headers.clone())
                };
                resp = hop_req
                    .send()
                    .await
                    .map_err(|e| CoreError::Upstream(format!("redirect request failed: {e}")))?;
            }
        }

        let status = resp.status();
        let content_type = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let content_encoding = resp
            .headers()
            .get(CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let raw_bytes = resp
            .bytes()
            .await
            .map_err(|e| CoreError::Upstream(format!("failed reading response body: {e}")))?;
        let bytes = decode_content_encodings(raw_bytes.to_vec(), &content_encoding)?;

        tool_span.record("http.status_code", status.as_u16());
        tool_span.record("http.response.content_type", content_type.as_str());
        tool_span.record("http.response.size", bytes.len() as u64);

        // Trace capture: downstream_error & downstream_response (`tool.go:484-508`)
        if status.as_u16() >= 400 && self.trace_capture.downstream_error.enabled {
            let preview = truncate_utf8(
                &String::from_utf8_lossy(&bytes),
                self.trace_capture.downstream_error.max_body_length,
            );
            tool_span.record("http.response.error_preview", preview.as_str());
            tracing::warn!(
                parent: &tool_span,
                status = status.as_u16(),
                error_preview = %preview,
                "http.error_response"
            );
        }
        if self.trace_capture.downstream_response.enabled {
            let body_preview = truncate_utf8(
                &String::from_utf8_lossy(&bytes),
                self.trace_capture.downstream_response.max_body_length,
            );
            tool_span.record("http.response.body", body_preview.as_str());
        }

        // Response handler chain: Image -> Audio -> Text (`unla/internal/core/handler.go:21-151`)
        if content_type.starts_with("image/") {
            let mut res = CallToolResult {
                content: vec![ContentItem::Image {
                    data: STANDARD.encode(&bytes),
                    mime_type: content_type,
                }],
                is_error: false,
                result_type: None,
                meta: None,
            };
            merge_tool_result_meta(&mut res, tool.meta.as_ref());
            return Ok(res);
        }
        if content_type.starts_with("audio/") {
            let mut res = CallToolResult {
                content: vec![ContentItem::Audio {
                    data: STANDARD.encode(&bytes),
                    mime_type: content_type,
                }],
                is_error: false,
                result_type: None,
                meta: None,
            };
            merge_tool_result_meta(&mut res, tool.meta.as_ref());
            return Ok(res);
        }

        let body_text = String::from_utf8_lossy(&bytes).into_owned();
        let rendered = if tool.response_body.is_empty() {
            body_text
        } else {
            ctx.response.data =
                preprocess_response_data(serde_json::from_slice(&bytes).unwrap_or(Value::Null));
            ctx.response.body = body_text;
            render_template(&tool.response_body, &ctx)?
        };

        let mut res = CallToolResult::text(rendered, status.as_u16() >= 400);
        merge_tool_result_meta(&mut res, tool.meta.as_ref());
        Ok(res)
    }

    fn build_proxy_template_context(
        incoming_req: Option<&RequestWrapper>,
        server_config: Option<&BTreeMap<String, String>>,
    ) -> Result<TemplateContext, CoreError> {
        let mut ctx = TemplateContext::new();
        if let Some(req) = incoming_req {
            ctx.request = req.clone();
        }
        if let Some(cfg) = server_config
            && !cfg.is_empty()
        {
            let mut rendered = BTreeMap::new();
            for (k, v) in cfg {
                rendered.insert(k.clone(), render_template(v, &ctx)?);
            }
            ctx.config = rendered;
        }
        Ok(ctx)
    }

    fn render_proxy_url(raw_url: &str, ctx: &TemplateContext) -> Result<String, CoreError> {
        if raw_url.contains("{{") {
            Ok(render_template(raw_url, ctx)?)
        } else {
            Ok(raw_url.to_string())
        }
    }

    fn build_proxy_forward_headers(
        &self,
        ctx: &TemplateContext,
        incoming_req: Option<&RequestWrapper>,
        configured_headers: Option<&BTreeMap<String, String>>,
    ) -> Result<HeaderMap, CoreError> {
        let mut out = HeaderMap::new();
        if let Some(req) = incoming_req {
            for (k, v) in &req.headers {
                if is_hop_by_hop_or_protocol_header(k) || self.should_ignore_header(k) {
                    continue;
                }
                if let (Ok(hn), Ok(hv)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                    out.insert(hn, hv);
                }
            }
        }
        if let Some(cfg_hdrs) = configured_headers
            && !cfg_hdrs.is_empty()
        {
            for (k, tmpl) in cfg_hdrs {
                let rendered = render_template(tmpl, ctx)?;
                if let Ok(hn) = HeaderName::from_bytes(k.as_bytes()) {
                    // Strip any client-supplied copy first to prevent header spoofing.
                    out.remove(&hn);
                    if !rendered.is_empty()
                        && let Ok(hv) = HeaderValue::from_str(&rendered)
                    {
                        out.insert(hn, hv);
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn proxy_mcp_http(
        &self,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_streamable_with_options(
            upstream_url,
            upstream_url,
            rpc,
            None,
            &ProxyUpstreamOptions::default(),
        )
        .await
    }

    pub async fn proxy_mcp_streamable(
        &self,
        server_key: &str,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_streamable_with_options(
            server_key,
            upstream_url,
            rpc,
            None,
            &ProxyUpstreamOptions::default(),
        )
        .await
    }

    pub async fn proxy_mcp_streamable_with_request(
        &self,
        server_key: &str,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_streamable_with_options(
            server_key,
            upstream_url,
            rpc,
            incoming_req,
            &ProxyUpstreamOptions::default(),
        )
        .await
    }

    pub async fn proxy_mcp_streamable_with_headers(
        &self,
        server_key: &str,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
        configured_headers: Option<&BTreeMap<String, String>>,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_streamable_with_options(
            server_key,
            upstream_url,
            rpc,
            incoming_req,
            &ProxyUpstreamOptions {
                configured_headers,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn proxy_mcp_streamable_with_options(
        &self,
        server_key: &str,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
        opts: &ProxyUpstreamOptions<'_>,
    ) -> Result<JsonRpcResponse, CoreError> {
        let ctx = Self::build_proxy_template_context(incoming_req, opts.server_config)?;
        let resolved_url = Self::render_proxy_url(upstream_url, &ctx)?;
        let fwd_headers = self.build_proxy_forward_headers(&ctx, incoming_req, opts.configured_headers)?;
        let rpc_client = self.client_for_upstream(&resolved_url, opts.proxy, false).await?;

        // Ensure upstream Streamable HTTP MCP server completed initialize + notifications/initialized handshake.
        let session = self
            .ensure_streamable_initialized(&rpc_client, server_key, &resolved_url, &fwd_headers)
            .await?;

        if rpc.method == "initialize"
            && let Some(cached) = session.init_result
        {
            return Ok(JsonRpcResponse::ok(rpc.id.clone(), cached));
        }

        match self
            .send_streamable_rpc(
                &rpc_client,
                server_key,
                &resolved_url,
                rpc,
                &fwd_headers,
                session.session_id.as_deref(),
            )
            .await
        {
            Ok(resp) => Ok(resp),
            Err(first_err) => {
                // Evict stale upstream session (e.g. upstream restarted and expired Mcp-Session-Id),
                // re-handshake once, and retry the RPC transparently.
                self.streamable_sessions.write().await.remove(server_key);
                let refreshed = self
                    .ensure_streamable_initialized(&rpc_client, server_key, &resolved_url, &fwd_headers)
                    .await
                    .map_err(|_| first_err)?;
                self.send_streamable_rpc(
                    &rpc_client,
                    server_key,
                    &resolved_url,
                    rpc,
                    &fwd_headers,
                    refreshed.session_id.as_deref(),
                )
                .await
            }
        }
    }

    async fn ensure_streamable_initialized(
        &self,
        client: &reqwest::Client,
        server_key: &str,
        upstream_url: &str,
        fwd_headers: &HeaderMap,
    ) -> Result<UpstreamStreamableSession, CoreError> {
        if let Some(existing) = self.streamable_sessions.read().await.get(server_key).cloned()
            && existing.initialized
        {
            return Ok(existing);
        }

        let _lock = self.streamable_init_lock.lock().await;
        if let Some(existing) = self.streamable_sessions.read().await.get(server_key).cloned()
            && existing.initialized
        {
            return Ok(existing);
        }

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
        let init_resp = self
            .send_streamable_rpc(client, server_key, upstream_url, &init_req, fwd_headers, None)
            .await?;
        if let Some(err) = init_resp.error {
            return Err(CoreError::Upstream(format!(
                "upstream streamable initialize failed: {} ({})",
                err.message, err.code
            )));
        }

        let sid = self
            .streamable_sessions
            .read()
            .await
            .get(server_key)
            .and_then(|s| s.session_id.clone());

        // Send notifications/initialized (best-effort 202/200)
        let notif = JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: None,
            method: "notifications/initialized".into(),
            params: None,
        };
        let mut nreq = client
            .post(upstream_url)
            .headers(fwd_headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream");
        if let Some(ref s) = sid {
            nreq = nreq.header("Mcp-Session-Id", s);
        }
        if let Err(err) = nreq.json(&notif).send().await {
            tracing::debug!(url = %upstream_url, error = %err, "upstream notifications/initialized send failed");
        }

        let sess = UpstreamStreamableSession {
            session_id: sid,
            init_result: init_resp.result,
            initialized: true,
        };
        self.streamable_sessions
            .write()
            .await
            .insert(server_key.to_string(), sess.clone());
        Ok(sess)
    }

    async fn post_streamable_rpc_raw(
        client: &reqwest::Client,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
        fwd_headers: &HeaderMap,
        session_id: Option<&str>,
    ) -> Result<(JsonRpcResponse, Option<String>), CoreError> {
        let mut req = client
            .post(upstream_url)
            .headers(fwd_headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .header(ACCEPT, "application/json, text/event-stream");

        if let Some(sid) = session_id {
            req = req.header("Mcp-Session-Id", sid);
        }

        let resp = req
            .json(rpc)
            .send()
            .await
            .map_err(|e| CoreError::Upstream(format!("upstream mcp proxy error: {e}")))?;

        let new_sid = resp
            .headers()
            .get("Mcp-Session-Id")
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);

        if !resp.status().is_success() {
            return Err(CoreError::Upstream(format!(
                "upstream mcp server returned status {}",
                resp.status()
            )));
        }

        let ct = resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        if ct.contains("text/event-stream") {
            let text = resp
                .text()
                .await
                .map_err(|e| CoreError::Upstream(format!("read sse streamable response: {e}")))?;
            for line in text.lines() {
                if let Some(data) = line.strip_prefix("data:").map(str::trim)
                    && let Ok(parsed) = serde_json::from_str::<JsonRpcResponse>(data)
                {
                    return Ok((parsed, new_sid));
                }
            }
            return Err(CoreError::Upstream("no json-rpc response in sse stream".into()));
        }

        let parsed = resp
            .json::<JsonRpcResponse>()
            .await
            .map_err(|e| CoreError::Upstream(format!("invalid upstream json-rpc response: {e}")))?;
        Ok((parsed, new_sid))
    }

    async fn send_streamable_rpc(
        &self,
        client: &reqwest::Client,
        server_key: &str,
        upstream_url: &str,
        rpc: &JsonRpcRequest,
        fwd_headers: &HeaderMap,
        session_id: Option<&str>,
    ) -> Result<JsonRpcResponse, CoreError> {
        let (parsed, new_sid) =
            Self::post_streamable_rpc_raw(client, upstream_url, rpc, fwd_headers, session_id).await?;
        if let Some(sid) = new_sid {
            let mut guard = self.streamable_sessions.write().await;
            let entry = guard.entry(server_key.to_string()).or_default();
            entry.session_id = Some(sid);
        }
        Ok(parsed)
    }

    pub async fn proxy_mcp_sse(
        &self,
        server_key: &str,
        sse_url: &str,
        rpc: &JsonRpcRequest,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_sse_with_options(server_key, sse_url, rpc, None, &ProxyUpstreamOptions::default())
            .await
    }

    pub async fn proxy_mcp_sse_with_request(
        &self,
        server_key: &str,
        sse_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_sse_with_options(
            server_key,
            sse_url,
            rpc,
            incoming_req,
            &ProxyUpstreamOptions::default(),
        )
        .await
    }

    pub async fn proxy_mcp_sse_with_headers(
        &self,
        server_key: &str,
        sse_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
        configured_headers: Option<&BTreeMap<String, String>>,
    ) -> Result<JsonRpcResponse, CoreError> {
        self.proxy_mcp_sse_with_options(
            server_key,
            sse_url,
            rpc,
            incoming_req,
            &ProxyUpstreamOptions {
                configured_headers,
                ..Default::default()
            },
        )
        .await
    }

    pub async fn proxy_mcp_sse_with_options(
        &self,
        server_key: &str,
        sse_url: &str,
        rpc: &JsonRpcRequest,
        incoming_req: Option<&RequestWrapper>,
        opts: &ProxyUpstreamOptions<'_>,
    ) -> Result<JsonRpcResponse, CoreError> {
        let ctx = Self::build_proxy_template_context(incoming_req, opts.server_config)?;
        let resolved_url = Self::render_proxy_url(sse_url, &ctx)?;
        let fwd_headers = self.build_proxy_forward_headers(&ctx, incoming_req, opts.configured_headers)?;
        let sse_client = self.client_for_upstream(&resolved_url, opts.proxy, true).await?;
        let conn = self
            .get_or_connect_sse(&sse_client, server_key, &resolved_url, &fwd_headers, opts.proxy)
            .await?;

        if rpc.method == "initialize"
            && let Some(cached) = conn.init_result.clone()
        {
            return Ok(JsonRpcResponse::ok(rpc.id.clone(), cached));
        }

        self.send_sse_rpc(&conn, rpc, &fwd_headers).await
    }

    async fn send_sse_rpc(
        &self,
        conn: &SseUpstreamConn,
        rpc: &JsonRpcRequest,
        fwd_headers: &HeaderMap,
    ) -> Result<JsonRpcResponse, CoreError> {
        let rpc_id_key = rpc
            .id
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into());
        let (tx, rx) = oneshot::channel();
        conn.pending.lock().await.insert(rpc_id_key.clone(), tx);

        let post_resp = conn
            .rpc_client
            .post(&conn.post_url)
            .headers(fwd_headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .json(rpc)
            .send()
            .await
            .map_err(|e| CoreError::Upstream(format!("upstream sse post error: {e}")))?;

        if !post_resp.status().is_success() {
            conn.pending.lock().await.remove(&rpc_id_key);
            return Err(CoreError::Upstream(format!(
                "upstream sse post returned status {}",
                post_resp.status()
            )));
        }

        // Some SSE servers return JSON directly on POST, others push via SSE stream.
        let ct = post_resp
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        if ct.contains("application/json")
            && let Ok(direct) = post_resp.json::<JsonRpcResponse>().await
        {
            conn.pending.lock().await.remove(&rpc_id_key);
            return Ok(direct);
        }

        tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .map_err(|_| CoreError::Upstream("upstream sse response timed out".into()))?
            .map_err(|_| CoreError::Upstream("upstream sse stream closed".into()))
    }

    async fn connect_raw_sse(
        &self,
        sse_client: &reqwest::Client,
        sse_url: &str,
        fwd_headers: &HeaderMap,
        proxy: Option<&ProxyConfig>,
    ) -> Result<SseUpstreamConn, CoreError> {
        let mut resp = sse_client
            .get(sse_url)
            .headers(fwd_headers.clone())
            .header(ACCEPT, "text/event-stream")
            .send()
            .await
            .map_err(|e| CoreError::Upstream(format!("connect upstream sse '{sse_url}': {e}")))?;
        if !resp.status().is_success() {
            return Err(CoreError::Upstream(format!(
                "upstream sse connect returned status {}",
                resp.status()
            )));
        }

        let base_url =
            Url::parse(sse_url).map_err(|e| CoreError::BadRequest(format!("invalid sse url: {e}")))?;
        let mut buf = String::new();
        let mut cur_event = String::new();
        let mut cur_data = String::new();
        let mut post_url: Option<String> = None;

        while let Some(bytes) = tokio::time::timeout(Duration::from_secs(10), resp.chunk())
            .await
            .map_err(|_| CoreError::Upstream("timeout waiting for sse endpoint event".into()))?
            .map_err(|e| CoreError::Upstream(format!("sse read error: {e}")))?
        {
            buf.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(idx) = buf.find('\n') {
                let line = buf[..idx].trim_end_matches('\r').to_string();
                buf.drain(..=idx);
                if line.is_empty() {
                    if cur_event == "endpoint" && !cur_data.is_empty() {
                        let resolved = base_url
                            .join(cur_data.trim())
                            .map_err(|e| CoreError::Upstream(format!("invalid sse endpoint uri: {e}")))?;
                        post_url = Some(resolved.to_string());
                        cur_event.clear();
                        cur_data.clear();
                        break;
                    }
                    cur_event.clear();
                    cur_data.clear();
                } else if let Some(ev) = line.strip_prefix("event:") {
                    cur_event = ev.trim().to_string();
                } else if let Some(d) = line.strip_prefix("data:") {
                    cur_data.push_str(d.trim());
                }
            }
            if post_url.is_some() {
                break;
            }
        }

        let post_url =
            post_url.ok_or_else(|| CoreError::Upstream("upstream sse did not emit endpoint".into()))?;
        let rpc_client = self.client_for_upstream(&post_url, proxy, false).await?;
        let pending: Arc<Mutex<HashMap<String, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let pending_bg = pending.clone();
        let alive_bg = alive.clone();
        let join = tokio::spawn(async move {
            let mut ev_name = String::new();
            let mut ev_data = String::new();
            while let Ok(Some(bytes)) = resp.chunk().await {
                buf.push_str(&String::from_utf8_lossy(&bytes));
                while let Some(idx) = buf.find('\n') {
                    let line = buf[..idx].trim_end_matches('\r').to_string();
                    buf.drain(..=idx);
                    if line.is_empty() {
                        if (ev_name.is_empty() || ev_name == "message")
                            && !ev_data.is_empty()
                            && let Ok(rpc_resp) = serde_json::from_str::<JsonRpcResponse>(&ev_data)
                        {
                            let key = rpc_resp
                                .id
                                .as_ref()
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "null".into());
                            if let Some(tx) = pending_bg.lock().await.remove(&key)
                                && let Err(err) = tx.send(rpc_resp)
                            {
                                tracing::trace!(key = %key, error = ?err, "pending rpc caller dropped before response");
                            }
                        }
                        ev_name.clear();
                        ev_data.clear();
                    } else if let Some(ev) = line.strip_prefix("event:") {
                        ev_name = ev.trim().to_string();
                    } else if let Some(d) = line.strip_prefix("data:") {
                        ev_data.push_str(d.trim());
                    }
                }
            }
            alive_bg.store(false, std::sync::atomic::Ordering::Relaxed);
        });

        let mut conn = SseUpstreamConn {
            post_url,
            rpc_client,
            pending,
            alive,
            init_result: None,
            abort_handle: join.abort_handle(),
        };

        // Perform automatic MCP initialize + notifications/initialized handshake over SSE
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
        let init_resp = self.send_sse_rpc(&conn, &init_req, fwd_headers).await?;
        if let Some(err) = init_resp.error {
            return Err(CoreError::Upstream(format!(
                "upstream sse initialize failed: {} ({})",
                err.message, err.code
            )));
        }
        conn.init_result = init_resp.result;

        let notif = JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: None,
            method: "notifications/initialized".into(),
            params: None,
        };
        let _ = conn
            .rpc_client
            .post(&conn.post_url)
            .headers(fwd_headers.clone())
            .header(CONTENT_TYPE, "application/json")
            .json(&notif)
            .send()
            .await;

        Ok(conn)
    }

    async fn get_or_connect_sse(
        &self,
        sse_client: &reqwest::Client,
        server_key: &str,
        sse_url: &str,
        fwd_headers: &HeaderMap,
        proxy: Option<&ProxyConfig>,
    ) -> Result<Arc<SseUpstreamConn>, CoreError> {
        let mut guard = self.sse_upstreams.lock().await;
        if let Some(existing) = guard.get(server_key)
            && existing.alive.load(std::sync::atomic::Ordering::Relaxed)
        {
            return Ok(existing.clone());
        }

        let conn = Arc::new(
            self.connect_raw_sse(sse_client, sse_url, fwd_headers, proxy)
                .await?,
        );
        guard.insert(server_key.to_string(), conn.clone());
        Ok(conn)
    }

    /// Ensures the upstream HTTP/SSE session has completed `initialize` and returns its
    /// non-empty `instructions` string if provided by the upstream server.
    pub async fn upstream_init_instructions(
        &self,
        server_type: &str,
        server_key: &str,
        upstream_url: &str,
        incoming_req: Option<&RequestWrapper>,
        opts: &ProxyUpstreamOptions<'_>,
    ) -> Result<Option<String>, CoreError> {
        let ctx = Self::build_proxy_template_context(incoming_req, opts.server_config)?;
        let resolved_url = Self::render_proxy_url(upstream_url, &ctx)?;
        let fwd_headers = self.build_proxy_forward_headers(&ctx, incoming_req, opts.configured_headers)?;

        let init_result = if server_type == "sse" {
            let sse_client = self.client_for_upstream(&resolved_url, opts.proxy, true).await?;
            let conn = self
                .get_or_connect_sse(&sse_client, server_key, &resolved_url, &fwd_headers, opts.proxy)
                .await?;
            conn.init_result.clone()
        } else {
            let rpc_client = self.client_for_upstream(&resolved_url, opts.proxy, false).await?;
            let session = self
                .ensure_streamable_initialized(&rpc_client, server_key, &resolved_url, &fwd_headers)
                .await?;
            session.init_result
        };

        Ok(init_result
            .as_ref()
            .and_then(|r| r.get("instructions"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned))
    }

    /// Performs an isolated, one-shot probe against an HTTP/SSE MCP server (`initialize` + `tools/list`)
    /// without polluting `streamable_sessions` or `sse_upstreams`.
    pub async fn probe_mcp_upstream(&self, ms: &MCPServerConfig) -> Result<UpstreamProbeData, CoreError> {
        let raw_url = ms
            .url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| {
                CoreError::BadRequest(format!("{} mcpServer '{}' missing url", ms.server_type, ms.name))
            })?;
        // Design-time probe does not substitute .Config / .Request template values;
        // connect using the raw URL and raw header strings as configured.
        let resolved_url = raw_url.to_string();
        let mut fwd_headers = HeaderMap::new();
        for (k, v) in &ms.headers {
            if let (Ok(hn), Ok(hv)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                fwd_headers.insert(hn, hv);
            }
        }

        let tools_req = JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: Some(json!("__gateway_probe_tools__")),
            method: "tools/list".into(),
            params: Some(json!({})),
        };

        match ms.server_type.as_str() {
            "streamable-http" => {
                let rpc_client = self
                    .client_for_upstream(&resolved_url, ms.proxy.as_ref(), false)
                    .await?;
                let init_req = JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: Some(json!("__gateway_probe_init__")),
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
                let (init_resp, sid) =
                    Self::post_streamable_rpc_raw(&rpc_client, &resolved_url, &init_req, &fwd_headers, None)
                        .await?;
                if let Some(err) = init_resp.error {
                    return Err(CoreError::Upstream(format!(
                        "upstream streamable initialize failed: {} ({})",
                        err.message, err.code
                    )));
                }

                let notif = JsonRpcRequest {
                    jsonrpc: "2.0".into(),
                    id: None,
                    method: "notifications/initialized".into(),
                    params: None,
                };
                let mut nreq = rpc_client
                    .post(&resolved_url)
                    .headers(fwd_headers.clone())
                    .header(CONTENT_TYPE, "application/json")
                    .header(ACCEPT, "application/json, text/event-stream");
                if let Some(ref s) = sid {
                    nreq = nreq.header("Mcp-Session-Id", s);
                }
                if let Err(err) = nreq.json(&notif).send().await {
                    tracing::debug!(url = %resolved_url, error = %err, "upstream notifications/initialized send failed");
                }

                let (tools_resp, _) = Self::post_streamable_rpc_raw(
                    &rpc_client,
                    &resolved_url,
                    &tools_req,
                    &fwd_headers,
                    sid.as_deref(),
                )
                .await?;

                if let Some(ref s) = sid
                    && let Err(err) = rpc_client
                        .delete(&resolved_url)
                        .headers(fwd_headers.clone())
                        .header("Mcp-Session-Id", s)
                        .send()
                        .await
                {
                    tracing::debug!(url = %resolved_url, error = %err, "upstream session cleanup DELETE failed");
                }

                if let Some(err) = tools_resp.error {
                    return Err(CoreError::Upstream(format!(
                        "upstream tools/list failed: {} ({})",
                        err.message, err.code
                    )));
                }
                let tools = tools_resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("tools"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let upstream_instructions = init_resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("instructions"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let server_info = init_resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("serverInfo"))
                    .cloned();

                Ok(UpstreamProbeData {
                    tools,
                    upstream_instructions,
                    server_info,
                    warnings: Vec::new(),
                })
            }
            "sse" => {
                let sse_client = self
                    .client_for_upstream(&resolved_url, ms.proxy.as_ref(), true)
                    .await?;
                let conn = self
                    .connect_raw_sse(&sse_client, &resolved_url, &fwd_headers, ms.proxy.as_ref())
                    .await?;
                let tools_resp = self.send_sse_rpc(&conn, &tools_req, &fwd_headers).await?;
                if let Some(err) = tools_resp.error {
                    return Err(CoreError::Upstream(format!(
                        "upstream tools/list failed: {} ({})",
                        err.message, err.code
                    )));
                }
                let tools = tools_resp
                    .result
                    .as_ref()
                    .and_then(|r| r.get("tools"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let upstream_instructions = conn
                    .init_result
                    .as_ref()
                    .and_then(|r| r.get("instructions"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let server_info = conn
                    .init_result
                    .as_ref()
                    .and_then(|r| r.get("serverInfo"))
                    .cloned();
                // Dropping `conn` here aborts the temporary SSE reader task immediately.
                Ok(UpstreamProbeData {
                    tools,
                    upstream_instructions,
                    server_info,
                    warnings: Vec::new(),
                })
            }
            other => Err(CoreError::BadRequest(format!(
                "unsupported http/sse mcpServer type '{other}' for probe"
            ))),
        }
    }
}

fn is_transport_hop_by_hop_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "content-length"
            | "accept-encoding"
            | "connection"
            | "transfer-encoding"
            | "keep-alive"
            | "upgrade"
            | "te"
            | "trailer"
            | "proxy-connection"
            | "proxy-authorization"
    )
}

fn is_hop_by_hop_or_protocol_header(name: &str) -> bool {
    is_transport_hop_by_hop_header(name)
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "content-type" | "accept" | "mcp-session-id" | "mcp-protocol-version" | "mcp-method" | "mcp-name"
        )
}

fn merge_tool_result_meta(res: &mut CallToolResult, tool_meta: Option<&BTreeMap<String, Value>>) {
    let Some(tm) = tool_meta.filter(|m| !m.is_empty()) else {
        return;
    };
    let meta = res.meta.get_or_insert_with(Map::new);
    for (k, v) in tm {
        meta.entry(k.clone()).or_insert_with(|| v.clone());
    }
}

fn percent_encode_path_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

fn apply_arg_defaults(tool: &ToolConfig, mut args: Map<String, Value>) -> Map<String, Value> {
    for arg in &tool.args {
        if !args.contains_key(&arg.name) {
            let v = if arg.default.is_empty() {
                Value::String(String::new())
            } else {
                match arg.arg_type.as_str() {
                    "boolean" => Value::Bool(arg.default == "true"),
                    "integer" => arg
                        .default
                        .parse::<i64>()
                        .map(|n| Value::Number(n.into()))
                        .unwrap_or_else(|_| Value::String(arg.default.clone())),
                    "number" => arg
                        .default
                        .parse::<f64>()
                        .ok()
                        .and_then(serde_json::Number::from_f64)
                        .map(Value::Number)
                        .unwrap_or_else(|| Value::String(arg.default.clone())),
                    _ => Value::String(arg.default.clone()),
                }
            };
            args.insert(arg.name.clone(), v);
        }
    }
    args
}

fn scalar_to_str(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

/// Decodes one or more chained HTTP `Content-Encoding` tokens in reverse order
/// (aligned with `unla/internal/core/tool.go:readDecodedResponseBody`).
pub fn decode_content_encodings(mut body: Vec<u8>, header: &str) -> Result<Vec<u8>, CoreError> {
    let encodings: Vec<String> = header
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "identity")
        .collect();

    for enc in encodings.iter().rev() {
        body = match enc.as_str() {
            "gzip" | "x-gzip" => {
                let mut dec = GzDecoder::new(&body[..]);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| CoreError::Upstream(format!("gzip decode failed: {e}")))?;
                out
            }
            "br" => {
                let mut dec = brotli::Decompressor::new(&body[..], 4096);
                let mut out = Vec::new();
                dec.read_to_end(&mut out)
                    .map_err(|e| CoreError::Upstream(format!("brotli decode failed: {e}")))?;
                out
            }
            "zstd" => zstd::stream::decode_all(&body[..])
                .map_err(|e| CoreError::Upstream(format!("zstd decode failed: {e}")))?,
            "deflate" => {
                let mut zdec = ZlibDecoder::new(&body[..]);
                let mut out = Vec::new();
                if zdec.read_to_end(&mut out).is_ok() {
                    out
                } else {
                    // Fallback to raw deflate stream (RFC 1951), matching `tool.go:86-89`.
                    let mut raw_dec = DeflateDecoder::new(&body[..]);
                    let mut raw_out = Vec::new();
                    raw_dec
                        .read_to_end(&mut raw_out)
                        .map_err(|e| CoreError::Upstream(format!("deflate decode failed: {e}")))?;
                    raw_out
                }
            }
            other => {
                return Err(CoreError::Upstream(format!(
                    "unsupported content encoding: {other}"
                )));
            }
        };
    }

    Ok(body)
}

/// Truncate UTF-8 text safely on char boundaries without panicking (matching `unla/pkg/utils/str.go:TruncateUTF8`).
pub fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if max_bytes == 0 || s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
