use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use futures_util::StreamExt;
use futures_util::stream::{self, BoxStream};
use mcp_config::mcp::CORSConfig;
use mcp_store::state::{EndpointTarget, HotState, ResolvedEndpoint};
use mcp_store::tenant_auth::TenantAuthState;
use mcp_template::context::RequestWrapper;
use opentelemetry::propagation::Extractor;
use opentelemetry::trace::{FutureExt as _, TraceContextExt};
use serde_json::{Map, Value, json};
use tracing::Instrument;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use crate::executor::{HttpExecutor, ProxyUpstreamOptions};
use crate::jwt::verify_tenant_jwt;
use crate::metrics::GatewayMetrics;
use crate::oauth::OAuthStore;
use crate::protocol::{
    APP_NAME, CallToolResult, ERR_CONNECTION_CLOSED, ERR_HEADER_MISMATCH, ERR_INTERNAL_ERROR,
    ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND, ERR_PARSE_ERROR,
    ERR_PROTOCOL_VERSION_MISMATCH, ERR_REQUEST_TIMEOUT, HEADER_LAST_EVENT_ID, HEADER_MCP_METHOD,
    HEADER_MCP_NAME, HEADER_MCP_PROTOCOL_VERSION, HEADER_MCP_SESSION_ID, JsonRpcRequest, JsonRpcResponse,
    LATEST_PROTOCOL_VERSION, META_PROTOCOL_VERSION, META_SERVER_INFO, PROTOCOL_VERSION_20260728,
};
use crate::session::{SessionStore, SseEvent};
use crate::stdio::StdioPool;
use tokio::sync::{broadcast, watch};

#[derive(Clone)]
pub struct GatewayAppState {
    pub hot_state: HotState,
    pub tenant_auth: TenantAuthState,
    pub sessions: SessionStore,
    pub executor: Arc<HttpExecutor>,
    pub stdio: StdioPool,
    pub oauth: Option<OAuthStore>,
    pub metrics: GatewayMetrics,
    pub metrics_enabled: bool,
    pub metrics_path: String,
}

impl GatewayAppState {
    pub fn new(hot_state: HotState, executor: HttpExecutor) -> Self {
        Self {
            hot_state,
            tenant_auth: TenantAuthState::default(),
            sessions: SessionStore::new(),
            executor: Arc::new(executor),
            stdio: StdioPool::new(),
            oauth: None,
            metrics: GatewayMetrics::default(),
            metrics_enabled: true,
            metrics_path: "/metrics".into(),
        }
    }

    pub fn with_tenant_auth(mut self, tenant_auth: TenantAuthState) -> Self {
        self.tenant_auth = tenant_auth;
        self
    }

    pub fn with_oauth(mut self, oauth: OAuthStore) -> Self {
        self.oauth = Some(oauth);
        self
    }

    pub fn with_sessions(mut self, sessions: SessionStore) -> Self {
        self.sessions = sessions;
        self
    }

    pub fn with_metrics(mut self, metrics: GatewayMetrics) -> Self {
        self.metrics = metrics;
        self
    }

    pub fn with_metrics_config(mut self, enabled: bool, path: String) -> Self {
        self.metrics_enabled = enabled;
        self.metrics_path = if path.trim().is_empty() {
            "/metrics".into()
        } else if path.starts_with('/') {
            path
        } else {
            format!("/{path}")
        };
        self
    }
}

pub fn gateway_router(state: GatewayAppState) -> Router {
    let mut router = Router::new()
        .route("/healthz", get(|| async { Json(json!({ "status": "ok" })) }))
        .route(
            "/health_check",
            get(|| async { Json(json!({ "status": "ok", "message": "Health check passed." })) }),
        )
        .route("/ready", get(|| async { Json(json!({ "status": "ready" })) }));

    if state.metrics_enabled {
        router = router.route(&state.metrics_path, get(handle_metrics));
    }

    router.route("/{*path}", any(dispatch_mcp)).with_state(state)
}

async fn handle_metrics(State(state): State<GatewayAppState>) -> Response {
    let body = state.metrics.render_text();
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        body,
    )
        .into_response()
}

struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

fn route_label_from_path(path: &str) -> &str {
    if path.ends_with("/sse") {
        "/:prefix/sse"
    } else if path.ends_with("/message") {
        "/:prefix/message"
    } else if path.ends_with("/mcp") {
        "/:prefix/mcp"
    } else {
        path
    }
}

async fn dispatch_mcp(
    State(state): State<GatewayAppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let path = uri.path();
    let route_label = route_label_from_path(path).to_string();
    state
        .metrics
        .http_requests_inflight
        .with_label_values(&[route_label.as_str()])
        .inc();
    let started = std::time::Instant::now();

    let parent_cx =
        opentelemetry::global::get_text_map_propagator(|prop| prop.extract(&HeaderExtractor(&headers)));
    let parent_trace_id = {
        let sc = parent_cx.span().span_context().clone();
        sc.is_valid().then(|| sc.trace_id().to_string())
    };
    let req_span = tracing::info_span!(
        "mcp.gateway.request",
        http.method = %method,
        http.path = %path,
        mcp.prefix = tracing::field::Empty,
        http.status_code = tracing::field::Empty,
        trace_id = tracing::field::Empty,
    );
    let _ = req_span.set_parent(parent_cx.clone());
    if let Some(ref tid) = parent_trace_id {
        req_span.record("trace_id", tid.as_str());
    } else {
        let sc = req_span.context().span().span_context().clone();
        if sc.is_valid() {
            let tid = sc.trace_id().to_string();
            req_span.record("trace_id", tid.as_str());
        }
    }

    let req_origin = headers
        .get("origin")
        .and_then(|v| v.to_str().ok())
        .map(ToOwned::to_owned);
    let snapshot = state.hot_state.snapshot();
    let matched = snapshot
        .match_prefix(path)
        .map(|(ep, suffix)| (ep.clone(), suffix.to_string()));

    let mut resp = match matched {
        None => protocol_error_response(
            StatusCode::NOT_FOUND,
            None,
            ERR_INVALID_REQUEST,
            "Invalid prefix",
            None,
        ),
        Some((ep, suffix)) => {
            req_span.record("mcp.prefix", ep.prefix.as_str());
            if method == Method::OPTIONS {
                let mut resp = StatusCode::NO_CONTENT.into_response();
                apply_cors(resp.headers_mut(), ep.cors.as_ref(), req_origin.as_deref());
                resp
            } else {
                let mut auth_denied: Option<Response> = None;
                let mut verified_jwt_claims: Option<BTreeMap<String, Value>> = None;
                let auth_mode = ep.auth_mode.as_deref().map(str::trim).filter(|s| !s.is_empty());

                match auth_mode {
                    Some(m) if m.eq_ignore_ascii_case("oauth2") => {
                        if let Some(oauth) = &state.oauth {
                            let ok = match extract_bearer_token(&headers) {
                                Some(tok) => oauth.verify_bearer(tok).await,
                                None => false,
                            };
                            if !ok {
                                auth_denied = Some(unauthorized_response(
                                    "OAuth",
                                    "Missing or invalid access token",
                                    ep.cors.as_ref(),
                                    req_origin.as_deref(),
                                ));
                            }
                        }
                    }
                    Some(m) if m.eq_ignore_ascii_case("none") => {
                        // Explicitly public route — bypasses tenant-level JWT auth.
                    }
                    mode => {
                        let explicit_jwt = mode.is_some_and(|m| m.eq_ignore_ascii_case("jwt"));
                        if explicit_jwt {
                            let tenant_secret = state.tenant_auth.get_secret(&ep.tenant);
                            let require_jwt = jwt_required_for_request(&method, &suffix, &body);
                            let token_opt =
                                extract_bearer_token(&headers).map(ToOwned::to_owned).or_else(|| {
                                    if method == Method::GET && suffix == "/sse" {
                                        extract_query_param(uri.query(), "token")
                                            .or_else(|| extract_query_param(uri.query(), "access_token"))
                                            .filter(|s| !s.is_empty())
                                    } else {
                                        None
                                    }
                                });

                            if !require_jwt {
                                // Discovery, handshake, and catalog listing (`initialize`, `tools/list`,
                                // `prompts/list`, `resources/list`, `server/discover`, `GET /sse`, etc.)
                                // do not require a JWT. If a valid tenant JWT is supplied anyway, verify it
                                // best-effort so Claims are available to session state or upstream proxies.
                                if let (Some(secret), Some(tok)) =
                                    (tenant_secret.as_deref(), token_opt.as_deref())
                                    && let Ok(claims) = verify_tenant_jwt(tok, secret.as_bytes())
                                {
                                    verified_jwt_claims = Some(claims);
                                }
                            } else {
                                // Invocation / execution (`tools/call`, `prompts/get`, `resources/read`,
                                // or unknown/malformed requests): strictly enforce tenant JWT verification.
                                match tenant_secret {
                                    None => {
                                        auth_denied = Some(unauthorized_response(
                                            "JWT",
                                            "Tenant JWT secret is not configured",
                                            ep.cors.as_ref(),
                                            req_origin.as_deref(),
                                        ));
                                    }
                                    Some(secret) => {
                                        if let Some(tok) = token_opt {
                                            match verify_tenant_jwt(&tok, secret.as_bytes()) {
                                                Ok(claims) => verified_jwt_claims = Some(claims),
                                                Err(reason) => {
                                                    auth_denied = Some(unauthorized_response(
                                                        "JWT",
                                                        &reason,
                                                        ep.cors.as_ref(),
                                                        req_origin.as_deref(),
                                                    ));
                                                }
                                            }
                                        } else if method == Method::POST && suffix == "/message" {
                                            // Allow Legacy SSE `/message` invocation without re-sending Authorization
                                            // only when the target session was JWT-verified on `GET /sse` for this prefix.
                                            let session_ok =
                                                match extract_query_param(uri.query(), "sessionId")
                                                    .filter(|s| !s.is_empty())
                                                {
                                                    Some(sid) => match state.sessions.get(&sid).await {
                                                        Some(sess) => {
                                                            sess.prefix == ep.prefix
                                                                && sess.request_info().await.jwt_verified
                                                        }
                                                        None => false,
                                                    },
                                                    None => false,
                                                };
                                            if !session_ok {
                                                auth_denied = Some(unauthorized_response(
                                                    "JWT",
                                                    "Missing authorization token",
                                                    ep.cors.as_ref(),
                                                    req_origin.as_deref(),
                                                ));
                                            }
                                        } else {
                                            auth_denied = Some(unauthorized_response(
                                                "JWT",
                                                "Missing authorization token",
                                                ep.cors.as_ref(),
                                                req_origin.as_deref(),
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(r) = auth_denied {
                    r
                } else {
                    let mut r = async {
                        tracing::debug!("request started");
                        match (method.clone(), suffix.as_str()) {
                            (Method::GET, "/sse") => {
                                handle_sse_connect(&state, &ep, &uri, &headers, verified_jwt_claims).await
                            }
                            (Method::POST, "/message") => {
                                match extract_query_param(uri.query(), "sessionId").filter(|s| !s.is_empty())
                                {
                                    Some(session_id) => {
                                        handle_sse_message(
                                            &state,
                                            &ep,
                                            &session_id,
                                            &uri,
                                            &headers,
                                            &body,
                                            verified_jwt_claims,
                                        )
                                        .await
                                    }
                                    None => {
                                        (StatusCode::NOT_FOUND, "Missing sessionId parameter").into_response()
                                    }
                                }
                            }
                            (Method::POST, "/mcp") => {
                                handle_streamable_post(
                                    &state,
                                    &ep,
                                    &uri,
                                    &headers,
                                    &body,
                                    verified_jwt_claims,
                                )
                                .await
                            }
                            (Method::GET, "/mcp") => {
                                handle_streamable_get(&state, &ep, &uri, &headers, verified_jwt_claims).await
                            }
                            (Method::DELETE, "/mcp") => handle_streamable_delete(&state, &headers).await,
                            (_, "/mcp") => {
                                let mut r = protocol_error_response(
                                    StatusCode::METHOD_NOT_ALLOWED,
                                    None,
                                    ERR_CONNECTION_CLOSED,
                                    "Method not allowed",
                                    None,
                                );
                                r.headers_mut().insert(
                                    axum::http::header::ALLOW,
                                    HeaderValue::from_static("GET, POST, DELETE"),
                                );
                                r
                            }
                            _ => protocol_error_response(
                                StatusCode::NOT_FOUND,
                                None,
                                ERR_INVALID_REQUEST,
                                "Invalid endpoint",
                                None,
                            ),
                        }
                    }
                    .instrument(req_span.clone())
                    .with_context(parent_cx)
                    .await;
                    apply_cors(r.headers_mut(), ep.cors.as_ref(), req_origin.as_deref());
                    r
                }
            }
        }
    };

    let elapsed = started.elapsed().as_secs_f64();
    let status_u16 = resp.status().as_u16();
    let status_str = status_u16.to_string();
    req_span.record("http.status_code", status_u16);
    if status_u16 >= 500 {
        tracing::error!(parent: &req_span, status = status_u16, latency_s = elapsed, "request completed with server error");
    } else if status_u16 >= 400 {
        tracing::debug!(parent: &req_span, status = status_u16, latency_s = elapsed, "request completed with client error");
    } else {
        tracing::debug!(parent: &req_span, status = status_u16, latency_s = elapsed, "request completed successfully");
    }
    state
        .metrics
        .http_requests_inflight
        .with_label_values(&[route_label.as_str()])
        .dec();
    state
        .metrics
        .http_requests_total
        .with_label_values(&[method.as_str(), route_label.as_str(), &status_str])
        .inc();
    state
        .metrics
        .http_request_duration_seconds
        .with_label_values(&[method.as_str(), route_label.as_str(), &status_str])
        .observe(elapsed);

    let _ = &mut resp;
    resp
}

fn jwt_required_for_request(method: &Method, suffix: &str, body: &[u8]) -> bool {
    // Transport-level stream setup and teardown never execute tools.
    if (*method == Method::GET && (suffix == "/sse" || suffix == "/mcp"))
        || (*method == Method::DELETE && suffix == "/mcp")
    {
        return false;
    }

    if *method == Method::POST && (suffix == "/mcp" || suffix == "/message") {
        #[derive(serde::Deserialize)]
        struct RpcMethodPeek {
            #[serde(default)]
            method: String,
        }
        if let Ok(peek) = serde_json::from_slice::<RpcMethodPeek>(body) {
            let m = peek.method.as_str();
            if m.starts_with("notifications/")
                || matches!(
                    m,
                    "initialize"
                        | "ping"
                        | "logging/setLevel"
                        | "server/discover"
                        | "tools/list"
                        | "prompts/list"
                        | "resources/list"
                        | "resources/templates/list"
                )
            {
                return false;
            }
        }
    }

    // Fail-closed: `tools/call`, `prompts/get`, `resources/read`, unknown methods,
    // or unparseable request bodies require strict JWT verification.
    true
}

struct SessionGaugeGuard {
    metrics: GatewayMetrics,
}

impl Drop for SessionGaugeGuard {
    fn drop(&mut self) {
        self.metrics.active_sessions.dec();
    }
}

fn live_sse_tail(
    rx: broadcast::Receiver<SseEvent>,
    closed_rx: watch::Receiver<bool>,
    guard: SessionGaugeGuard,
) -> BoxStream<'static, Result<Event, Infallible>> {
    stream::unfold(
        (rx, closed_rx, guard),
        |(mut rx, mut closed_rx, guard)| async move {
            if *closed_rx.borrow() {
                return None;
            }
            loop {
                tokio::select! {
                    changed = closed_rx.changed() => {
                        if changed.is_err() || *closed_rx.borrow() {
                            return None;
                        }
                    }
                    recv = rx.recv() => {
                        match recv {
                            Ok(ev) => {
                                let item = Ok::<Event, Infallible>(
                                    Event::default()
                                        .id(ev.id.to_string())
                                        .event(ev.event)
                                        .data(ev.data),
                                );
                                return Some((item, (rx, closed_rx, guard)));
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                }
            }
        },
    )
    .boxed()
}

async fn handle_sse_connect(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    uri: &Uri,
    headers: &HeaderMap,
    jwt_claims: Option<BTreeMap<String, Value>>,
) -> Response {
    if let Some(sid) = headers.get(HEADER_MCP_SESSION_ID).and_then(|v| v.to_str().ok())
        && let Some(session) = state.sessions.get(sid).await
    {
        let last_id = headers
            .get(HEADER_LAST_EVENT_ID)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let replay = session.events_since(last_id).await;
        let replay_stream = futures_replay_stream(replay);
        let stream: BoxStream<'static, Result<Event, Infallible>> =
            if let Some((rx, closed_rx)) = session.subscribe_live() {
                state.metrics.active_sessions.inc();
                let guard = SessionGaugeGuard {
                    metrics: state.metrics.clone(),
                };
                replay_stream.chain(live_sse_tail(rx, closed_rx, guard)).boxed()
            } else {
                replay_stream.boxed()
            };
        let mut resp = Sse::new(stream).keep_alive(KeepAlive::default()).into_response();
        if let Ok(hv) = HeaderValue::from_str(sid) {
            resp.headers_mut().insert(HEADER_MCP_SESSION_ID, hv);
        }
        return resp;
    }

    let initial_req = build_request_wrapper_with_jwt(headers, uri.query(), jwt_claims);
    let (session, rx, closed_rx) = state.sessions.create_with_request(&ep.prefix, initial_req).await;
    state.metrics.active_sessions.inc();
    let guard = SessionGaugeGuard {
        metrics: state.metrics.clone(),
    };
    let endpoint_uri = build_sse_endpoint_uri(ep, &session.id);
    let sid = session.id.clone();

    let first = stream::once(async move {
        Ok::<Event, Infallible>(Event::default().event("endpoint").data(endpoint_uri))
    });
    let tail = live_sse_tail(rx, closed_rx, guard);
    let stream: BoxStream<'static, Result<Event, Infallible>> = first.chain(tail).boxed();

    let mut resp = Sse::new(stream).keep_alive(KeepAlive::default()).into_response();
    if let Ok(hv) = HeaderValue::from_str(&sid) {
        resp.headers_mut().insert(HEADER_MCP_SESSION_ID, hv);
    }
    resp
}

fn build_sse_endpoint_uri(ep: &ResolvedEndpoint, session_id: &str) -> String {
    let base_endpoint = format!(
        "{}/message?sessionId={session_id}",
        ep.prefix.trim_end_matches('/')
    );
    match ep.sse_prefix.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(sp) => {
            let trimmed = sp.trim_end_matches('/');
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with('/') {
                format!("{trimmed}{base_endpoint}")
            } else {
                format!("/{trimmed}{base_endpoint}")
            }
        }
        None => base_endpoint,
    }
}

fn futures_replay_stream(
    replay: Vec<crate::session::SseEvent>,
) -> impl futures_util::Stream<Item = Result<Event, Infallible>> {
    stream::iter(replay.into_iter().map(|ev| {
        Ok::<Event, Infallible>(
            Event::default()
                .id(ev.id.to_string())
                .event(ev.event)
                .data(ev.data),
        )
    }))
}

fn protocol_error_response(
    status: StatusCode,
    id: Option<Value>,
    code: i64,
    message: impl Into<String>,
    data: Option<Value>,
) -> Response {
    (
        status,
        Json(JsonRpcResponse::err_with_data(id, code, message, data)),
    )
        .into_response()
}

fn server_capabilities() -> Value {
    json!({
        "experimental": {},
        "logging": {},
        "prompts": { "listChanged": false },
        "resources": { "subscribe": false, "listChanged": false },
        "tools": { "listChanged": true }
    })
}

enum RpcOutcome {
    Accepted,
    Ok(JsonRpcResponse),
    ProtocolErr(StatusCode, JsonRpcResponse),
}

async fn handle_sse_message(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    session_id: &str,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
    jwt_claims: Option<BTreeMap<String, Value>>,
) -> Response {
    let Some(session) = state.sessions.get(session_id).await else {
        return (StatusCode::NOT_FOUND, "Session not found").into_response();
    };
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type.contains("application/json") {
        return (
            StatusCode::NOT_ACCEPTABLE,
            "Unsupported Media Type: Content-Type must be application/json",
        )
            .into_response();
    }
    let rpc: JsonRpcRequest = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => return (StatusCode::BAD_REQUEST, "Invalid message").into_response(),
    };

    let live_req = build_request_wrapper_with_jwt(headers, uri.query(), jwt_claims);
    let merged_req = session.request_info().await.merge(&live_req);
    match execute_rpc(state, ep, &rpc, merged_req, false).await {
        RpcOutcome::Accepted => (StatusCode::ACCEPTED, "Accepted").into_response(),
        RpcOutcome::Ok(rpc_resp) => {
            let payload = serde_json::to_string(&rpc_resp).unwrap_or_default();
            session.send_event("message", payload).await;
            (StatusCode::ACCEPTED, "Accepted").into_response()
        }
        RpcOutcome::ProtocolErr(status, err_resp) => (status, Json(err_resp)).into_response(),
    }
}

fn decode_mcp_name_header(raw: &str) -> Result<String, String> {
    // Support RFC-style `=?base64?<payload>?=` encoding from `unla/internal/core/streamable.go:310-322`
    if let Some(inner) = raw.strip_prefix("=?base64?").and_then(|s| s.strip_suffix("?=")) {
        let bytes = STANDARD
            .decode(inner.as_bytes())
            .map_err(|e| format!("invalid base64: {e}"))?;
        return String::from_utf8(bytes).map_err(|e| format!("invalid utf-8: {e}"));
    }
    Ok(raw.to_string())
}

fn extract_body_protocol_version(rpc: &JsonRpcRequest) -> Option<&str> {
    let meta = rpc
        .params
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|m| m.get("_meta"))
        .and_then(Value::as_object)?;
    meta.get(META_PROTOCOL_VERSION).and_then(Value::as_str)
}

/// Strict validation matching `unla/internal/core/streamable.go:228-269`.
fn validate_modern_headers(headers: &HeaderMap, rpc: &JsonRpcRequest) -> Result<(), Box<JsonRpcResponse>> {
    let hdr_ver = headers
        .get(HEADER_MCP_PROTOCOL_VERSION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if hdr_ver.is_empty() {
        return Err(Box::new(JsonRpcResponse::err(
            rpc.id.clone(),
            ERR_HEADER_MISMATCH,
            format!("missing required header: {HEADER_MCP_PROTOCOL_VERSION}"),
        )));
    }
    let body_ver = extract_body_protocol_version(rpc).unwrap_or("");
    if body_ver.is_empty() {
        return Err(Box::new(JsonRpcResponse::err(
            rpc.id.clone(),
            ERR_HEADER_MISMATCH,
            format!("missing required request metadata: {META_PROTOCOL_VERSION}"),
        )));
    }
    if hdr_ver != body_ver {
        return Err(Box::new(JsonRpcResponse::err(
            rpc.id.clone(),
            ERR_HEADER_MISMATCH,
            format!(
                "{HEADER_MCP_PROTOCOL_VERSION} header value \"{hdr_ver}\" does not match body value \"{body_ver}\""
            ),
        )));
    }

    let hdr_method = headers
        .get(HEADER_MCP_METHOD)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if hdr_method.is_empty() {
        return Err(Box::new(JsonRpcResponse::err(
            rpc.id.clone(),
            ERR_HEADER_MISMATCH,
            format!("missing required header: {HEADER_MCP_METHOD}"),
        )));
    }
    if hdr_method != rpc.method {
        return Err(Box::new(JsonRpcResponse::err(
            rpc.id.clone(),
            ERR_HEADER_MISMATCH,
            format!(
                "{HEADER_MCP_METHOD} header value \"{hdr_method}\" does not match body value \"{}\"",
                rpc.method
            ),
        )));
    }

    let expected_name: Option<String> = match rpc.method.as_str() {
        "tools/call" | "prompts/get" => {
            let Some(params) = rpc.params.as_ref().and_then(Value::as_object) else {
                return Err(Box::new(JsonRpcResponse::err(
                    rpc.id.clone(),
                    ERR_HEADER_MISMATCH,
                    "invalid request parameters: expected object",
                )));
            };
            Some(
                params
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        }
        "resources/read" => {
            let Some(params) = rpc.params.as_ref().and_then(Value::as_object) else {
                return Err(Box::new(JsonRpcResponse::err(
                    rpc.id.clone(),
                    ERR_HEADER_MISMATCH,
                    "invalid request parameters: expected object",
                )));
            };
            Some(
                params
                    .get("uri")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        }
        _ => None,
    };

    if let Some(expected) = expected_name {
        let hdr_name = headers
            .get(HEADER_MCP_NAME)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if hdr_name.is_empty() {
            return Err(Box::new(JsonRpcResponse::err(
                rpc.id.clone(),
                ERR_HEADER_MISMATCH,
                format!("missing required header: {HEADER_MCP_NAME}"),
            )));
        }
        let decoded = decode_mcp_name_header(hdr_name).map_err(|e| {
            JsonRpcResponse::err(
                rpc.id.clone(),
                ERR_HEADER_MISMATCH,
                format!("invalid {HEADER_MCP_NAME} header: {e}"),
            )
        })?;
        if decoded != expected {
            return Err(Box::new(JsonRpcResponse::err(
                rpc.id.clone(),
                ERR_HEADER_MISMATCH,
                format!(
                    "{HEADER_MCP_NAME} header value \"{decoded}\" does not match body value \"{expected}\""
                ),
            )));
        }
    }

    Ok(())
}

async fn handle_streamable_post(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
    jwt_claims: Option<BTreeMap<String, Value>>,
) -> Response {
    // Validate Accept header (`unla/internal/core/streamable.go:106-113`)
    let accept = headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !(accept.contains("application/json") || accept.contains("*/*"))
        || !(accept.contains("text/event-stream") || accept.contains("*/*"))
    {
        return protocol_error_response(
            StatusCode::NOT_ACCEPTABLE,
            None,
            ERR_CONNECTION_CLOSED,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
            None,
        );
    }

    // Validate Content-Type header (`unla/internal/core/streamable.go:116-121`)
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type.contains("application/json") {
        return protocol_error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            None,
            ERR_CONNECTION_CLOSED,
            "Unsupported Media Type: Content-Type must be application/json",
            None,
        );
    }

    let rpc: JsonRpcRequest = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(_) => {
            return protocol_error_response(
                StatusCode::BAD_REQUEST,
                None,
                ERR_PARSE_ERROR,
                "Invalid JSON-RPC request",
                None,
            );
        }
    };

    let proto_hdr = headers
        .get(HEADER_MCP_PROTOCOL_VERSION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let is_modern = rpc.method == "server/discover"
        || proto_hdr == PROTOCOL_VERSION_20260728
        || extract_body_protocol_version(&rpc).is_some();

    let live_req = build_request_wrapper_with_jwt(headers, uri.query(), jwt_claims);

    if is_modern {
        if let Err(err_resp) = validate_modern_headers(headers, &rpc) {
            return (StatusCode::BAD_REQUEST, Json(*err_resp)).into_response();
        }
        let requested_version = extract_body_protocol_version(&rpc).unwrap_or("");
        if requested_version != PROTOCOL_VERSION_20260728 {
            return protocol_error_response(
                StatusCode::BAD_REQUEST,
                rpc.id.clone(),
                ERR_PROTOCOL_VERSION_MISMATCH,
                "Unsupported protocol version",
                Some(json!({
                    "supported": [PROTOCOL_VERSION_20260728],
                    "requested": requested_version,
                })),
            );
        }
        // Stateless 2026-07-28 rejects stateful lifecycle methods (`streamable.go:425-457, 561-564`)
        if matches!(
            rpc.method.as_str(),
            "initialize" | "ping" | "notifications/initialized" | "logging/setLevel"
        ) {
            return protocol_error_response(
                StatusCode::NOT_FOUND,
                rpc.id.clone(),
                ERR_METHOD_NOT_FOUND,
                "Method not found",
                None,
            );
        }

        return match execute_rpc(state, ep, &rpc, live_req, true).await {
            RpcOutcome::Ok(mut rpc_resp) => {
                if let Some(ref mut result_val) = rpc_resp.result {
                    modernize_result_value(&rpc.method, result_val);
                }
                (StatusCode::OK, Json(rpc_resp)).into_response()
            }
            RpcOutcome::Accepted => StatusCode::ACCEPTED.into_response(),
            RpcOutcome::ProtocolErr(status, err_resp) => (status, Json(err_resp)).into_response(),
        };
    }

    // Stateful Streamable HTTP (`unla/internal/core/streamable.go:136-185`)
    let sid_hdr = headers
        .get(HEADER_MCP_SESSION_ID)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    let (session_id, merged_req) = if rpc.method == "initialize" {
        if !sid_hdr.is_empty() {
            if state.sessions.get(sid_hdr).await.is_some() {
                return protocol_error_response(
                    StatusCode::BAD_REQUEST,
                    rpc.id.clone(),
                    ERR_INVALID_REQUEST,
                    "Invalid Request: Server already initialized",
                    None,
                );
            }
            return protocol_error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                rpc.id.clone(),
                ERR_INTERNAL_ERROR,
                "Failed to get session",
                None,
            );
        }
        let (handle, _rx, _closed) = state
            .sessions
            .create_with_type(&ep.prefix, "streamable", live_req.clone())
            .await;
        (handle.id, live_req)
    } else {
        let Some(session) = (!sid_hdr.is_empty()).then_some(sid_hdr) else {
            return protocol_error_response(
                StatusCode::NOT_FOUND,
                rpc.id.clone(),
                ERR_REQUEST_TIMEOUT,
                "Session not found",
                None,
            );
        };
        let Some(handle) = state.sessions.get(session).await else {
            return protocol_error_response(
                StatusCode::NOT_FOUND,
                rpc.id.clone(),
                ERR_REQUEST_TIMEOUT,
                "Session not found",
                None,
            );
        };
        let merged = handle.request_info().await.merge(&live_req);
        (session.to_string(), merged)
    };

    // Match `unla/internal/core/response.go:163-167`: stateful POST /mcp returns SSE framing `event: message\ndata: ...\n\n`.
    match execute_rpc(state, ep, &rpc, merged_req, false).await {
        RpcOutcome::Ok(rpc_resp) => {
            let payload = serde_json::to_string(&rpc_resp).unwrap_or_default();
            let sse_body = format!("event: message\ndata: {payload}\n\n");
            let mut resp = (
                StatusCode::OK,
                [
                    (axum::http::header::CONTENT_TYPE, "text/event-stream"),
                    (axum::http::header::CACHE_CONTROL, "no-cache"),
                    (axum::http::header::CONNECTION, "keep-alive"),
                ],
                sse_body,
            )
                .into_response();
            if let Ok(hv) = HeaderValue::from_str(&session_id) {
                resp.headers_mut().insert(HEADER_MCP_SESSION_ID, hv);
            }
            resp
        }
        RpcOutcome::Accepted => {
            let mut resp = StatusCode::ACCEPTED.into_response();
            if rpc.method == "initialize"
                && let Ok(hv) = HeaderValue::from_str(&session_id)
            {
                resp.headers_mut().insert(HEADER_MCP_SESSION_ID, hv);
            }
            resp
        }
        RpcOutcome::ProtocolErr(status, err_resp) => (status, Json(err_resp)).into_response(),
    }
}

async fn handle_streamable_get(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    uri: &Uri,
    headers: &HeaderMap,
    jwt_claims: Option<BTreeMap<String, Value>>,
) -> Response {
    let Some(sid) = headers
        .get(HEADER_MCP_SESSION_ID)
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
    else {
        let mut resp = protocol_error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            None,
            ERR_METHOD_NOT_FOUND,
            "Method not allowed",
            None,
        );
        resp.headers_mut()
            .insert(axum::http::header::ALLOW, HeaderValue::from_static("POST"));
        return resp;
    };
    let accept = headers
        .get(axum::http::header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !accept.contains("text/event-stream") {
        return protocol_error_response(
            StatusCode::NOT_ACCEPTABLE,
            None,
            ERR_INVALID_REQUEST,
            "Not Acceptable: Client must accept text/event-stream",
            None,
        );
    }
    if state.sessions.get(sid).await.is_none() {
        return protocol_error_response(
            StatusCode::NOT_FOUND,
            None,
            ERR_REQUEST_TIMEOUT,
            "Session not found",
            None,
        );
    }
    handle_sse_connect(state, ep, uri, headers, jwt_claims).await
}

async fn handle_streamable_delete(state: &GatewayAppState, headers: &HeaderMap) -> Response {
    let Some(sid) = headers
        .get(HEADER_MCP_SESSION_ID)
        .and_then(|v| v.to_str().ok())
        .filter(|s| !s.is_empty())
    else {
        let mut resp = protocol_error_response(
            StatusCode::METHOD_NOT_ALLOWED,
            None,
            ERR_METHOD_NOT_FOUND,
            "Method not allowed",
            None,
        );
        resp.headers_mut()
            .insert(axum::http::header::ALLOW, HeaderValue::from_static("POST"));
        return resp;
    };
    if state.sessions.remove(sid).await {
        // Match `unla/internal/core/streamable.go:379`: `c.Status(http.StatusOK)`.
        StatusCode::OK.into_response()
    } else {
        protocol_error_response(
            StatusCode::NOT_FOUND,
            None,
            ERR_REQUEST_TIMEOUT,
            "Session not found",
            None,
        )
    }
}

/// Modernizes JSON-RPC result objects for `2026-07-28` stateless mode (`unla/internal/core/response.go:171-206`).
fn modernize_result_value(method: &str, result: &mut Value) {
    let Some(obj) = result.as_object_mut() else {
        return;
    };
    obj.entry("resultType".to_string())
        .or_insert_with(|| Value::String("complete".into()));
    if matches!(
        method,
        "server/discover"
            | "tools/list"
            | "prompts/list"
            | "resources/list"
            | "resources/templates/list"
            | "resources/read"
    ) {
        obj.entry("ttlMs".to_string()).or_insert_with(|| json!(60_000));
        obj.entry("cacheScope".to_string())
            .or_insert_with(|| Value::String("private".into()));
    }
}

fn modernize_call_tool_result(res: &mut CallToolResult) {
    res.result_type = Some("complete".to_string());
}

async fn execute_rpc(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    rpc: &JsonRpcRequest,
    req_wrap: RequestWrapper,
    modern: bool,
) -> RpcOutcome {
    if rpc.method.starts_with("notifications/") {
        return RpcOutcome::Accepted;
    }

    let mcp_started = std::time::Instant::now();
    state
        .metrics
        .mcp_requests_inflight
        .with_label_values(&[rpc.method.as_str()])
        .inc();

    let id = rpc.id.clone();

    // Gateway-level protocol methods handled identically for both REST and Proxy backends
    // (`unla/internal/core/streamable.go:407-460, 560-600`).
    let outcome = match rpc.method.as_str() {
        "server/discover" => {
            let instructions = resolve_service_instructions(state, ep, &req_wrap)
                .await
                .unwrap_or_else(|| {
                    "MCP gateway exposing configured tools, prompts, and resources.".to_string()
                });
            let mut meta = Map::new();
            meta.insert(
                META_SERVER_INFO.to_string(),
                json!({
                    "name": APP_NAME,
                    "version": env!("CARGO_PKG_VERSION")
                }),
            );
            RpcOutcome::Ok(JsonRpcResponse::ok(
                id,
                json!({
                    "resultType": "complete",
                    "supportedVersions": [PROTOCOL_VERSION_20260728],
                    "capabilities": server_capabilities(),
                    "_meta": Value::Object(meta),
                    "instructions": instructions,
                    "ttlMs": 60_000,
                    "cacheScope": "private"
                }),
            ))
        }
        "initialize" => {
            if let Some(p) = &rpc.params
                && !p.is_object()
                && !p.is_null()
            {
                RpcOutcome::ProtocolErr(
                    StatusCode::BAD_REQUEST,
                    JsonRpcResponse::err(id, ERR_INVALID_PARAMS, "invalid initialize parameters"),
                )
            } else {
                let instructions = resolve_service_instructions(state, ep, &req_wrap)
                    .await
                    .unwrap_or_default();
                RpcOutcome::Ok(JsonRpcResponse::ok(
                    id,
                    json!({
                        "protocolVersion": LATEST_PROTOCOL_VERSION,
                        "capabilities": server_capabilities(),
                        "serverInfo": {
                            "name": APP_NAME,
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": instructions
                    }),
                ))
            }
        }
        "ping" | "logging/setLevel" => RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({}))),
        "resources/list" => RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "resources": [] }))),
        "resources/templates/list" => {
            RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "resourceTemplates": [] })))
        }
        "resources/read" => RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "contents": [] }))),
        "tools/list" => match &ep.target {
            EndpointTarget::RestServer {
                tools, tool_order, ..
            } => {
                let list: Vec<Value> = tool_order
                    .iter()
                    .filter_map(|name| tools.get(name))
                    .map(|t| serde_json::to_value(t.to_tool_schema()).unwrap_or(Value::Null))
                    .collect();
                RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "tools": list })))
            }
            EndpointTarget::ProxyServer(ms) => {
                match call_proxy_upstream(state, ep, ms, rpc, &req_wrap).await {
                    Ok(mut resp) => {
                        resp.id = id;
                        if let Some(tools) = resp
                            .result
                            .as_mut()
                            .and_then(|r| r.get_mut("tools"))
                            .and_then(Value::as_array_mut)
                        {
                            ms.apply_tools_list_policy(tools);
                        }
                        RpcOutcome::Ok(resp)
                    }
                    Err(_) => RpcOutcome::ProtocolErr(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        JsonRpcResponse::err(id, ERR_INTERNAL_ERROR, "Failed to fetch tools"),
                    ),
                }
            }
        },
        "tools/call" => {
            let Some(params) = rpc.params.as_ref().and_then(Value::as_object) else {
                state
                    .metrics
                    .mcp_requests_inflight
                    .with_label_values(&[rpc.method.as_str()])
                    .dec();
                return RpcOutcome::ProtocolErr(
                    StatusCode::BAD_REQUEST,
                    JsonRpcResponse::err(id, ERR_INVALID_PARAMS, "invalid tool call parameters"),
                );
            };
            let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let raw_args = params.get("arguments");
            let arguments = match raw_args {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(map)) => map.clone(),
                Some(_) => {
                    state
                        .metrics
                        .mcp_requests_inflight
                        .with_label_values(&[rpc.method.as_str()])
                        .dec();
                    return RpcOutcome::ProtocolErr(
                        StatusCode::BAD_REQUEST,
                        JsonRpcResponse::err(id, ERR_INVALID_PARAMS, "Invalid tool arguments"),
                    );
                }
            };

            let tool_started = std::time::Instant::now();
            state
                .metrics
                .tool_execution_inflight_requests
                .with_label_values(&[tool_name])
                .inc();

            let call_outcome = match &ep.target {
                EndpointTarget::RestServer { server, tools, .. } => {
                    if let Some(tool) = tools.get(tool_name) {
                        match state
                            .executor
                            .execute_rest_tool(server, tool, arguments, req_wrap)
                            .await
                        {
                            Ok(mut res) => {
                                if modern {
                                    modernize_call_tool_result(&mut res);
                                }
                                let ok = !res.is_error;
                                (
                                    ok,
                                    RpcOutcome::Ok(JsonRpcResponse::ok(
                                        id,
                                        serde_json::to_value(res).unwrap_or(Value::Null),
                                    )),
                                )
                            }
                            Err(e) => {
                                let mut err_res = CallToolResult::text(format!("Error: {e}"), true);
                                if let Some(tm) = &tool.meta
                                    && !tm.is_empty()
                                {
                                    let meta: Map<String, Value> =
                                        tm.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
                                    err_res.meta = Some(meta);
                                }
                                if modern {
                                    modernize_call_tool_result(&mut err_res);
                                }
                                (
                                    false,
                                    RpcOutcome::Ok(JsonRpcResponse::ok(
                                        id,
                                        serde_json::to_value(err_res).unwrap_or(Value::Null),
                                    )),
                                )
                            }
                        }
                    } else {
                        (
                            false,
                            RpcOutcome::ProtocolErr(
                                StatusCode::NOT_FOUND,
                                JsonRpcResponse::err(id, ERR_METHOD_NOT_FOUND, "Tool not found"),
                            ),
                        )
                    }
                }
                EndpointTarget::ProxyServer(ms) => {
                    if !ms.is_tool_allowed(tool_name) {
                        (
                            false,
                            RpcOutcome::ProtocolErr(
                                StatusCode::NOT_FOUND,
                                JsonRpcResponse::err(id, ERR_METHOD_NOT_FOUND, "Tool not found"),
                            ),
                        )
                    } else {
                        match call_proxy_upstream(state, ep, ms, rpc, &req_wrap).await {
                            Ok(mut resp) => {
                                resp.id = id;
                                if resp.error.is_none()
                                    && let Some(res_val) = resp.result.as_mut()
                                {
                                    ms.apply_tool_call_meta(tool_name, res_val);
                                }
                                (resp.error.is_none(), RpcOutcome::Ok(resp))
                            }
                            Err(e) => {
                                let mut err_res = CallToolResult::text(format!("Error: {e}"), true);
                                if modern {
                                    modernize_call_tool_result(&mut err_res);
                                }
                                (
                                    false,
                                    RpcOutcome::Ok(JsonRpcResponse::ok(
                                        id,
                                        serde_json::to_value(err_res).unwrap_or(Value::Null),
                                    )),
                                )
                            }
                        }
                    }
                }
            };

            state
                .metrics
                .tool_execution_inflight_requests
                .with_label_values(&[tool_name])
                .dec();
            let tool_elapsed = tool_started.elapsed().as_secs_f64();
            let status_lbl = if call_outcome.0 { "success" } else { "error" };
            state
                .metrics
                .tool_execution_total
                .with_label_values(&[tool_name, status_lbl])
                .inc();
            state
                .metrics
                .tool_execution_duration_seconds
                .with_label_values(&[tool_name, status_lbl])
                .observe(tool_elapsed);
            call_outcome.1
        }
        "prompts/list" => match &ep.target {
            EndpointTarget::RestServer { prompts, .. } => {
                let list: Vec<Value> = prompts
                    .values()
                    .map(|p| serde_json::to_value(p.to_prompt_schema()).unwrap_or(Value::Null))
                    .collect();
                RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "prompts": list })))
            }
            EndpointTarget::ProxyServer(ms) => {
                match call_proxy_upstream(state, ep, ms, rpc, &req_wrap).await {
                    Ok(mut resp) if resp.error.is_none() => {
                        resp.id = id;
                        RpcOutcome::Ok(resp)
                    }
                    _ => RpcOutcome::Ok(JsonRpcResponse::ok(id, json!({ "prompts": [] }))),
                }
            }
        },
        "prompts/get" => {
            let params = rpc.params.as_ref().and_then(Value::as_object);
            let name = params
                .and_then(|m| m.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if name.is_empty() {
                RpcOutcome::ProtocolErr(
                    StatusCode::BAD_REQUEST,
                    JsonRpcResponse::err(id, ERR_INVALID_PARAMS, "Invalid prompt get parameters"),
                )
            } else {
                let args = params.and_then(|m| m.get("arguments")).and_then(Value::as_object);
                match &ep.target {
                    EndpointTarget::RestServer { prompts, .. } => match prompts.get(name) {
                        Some(p) => {
                            let messages: Vec<Value> = p
                                .prompt_response
                                .iter()
                                .map(|msg| {
                                    let mut text = msg.content.text.clone();
                                    if let Some(arg_map) = args {
                                        for arg_def in &p.arguments {
                                            if let Some(v) = arg_map.get(&arg_def.name) {
                                                let repl = match v {
                                                    Value::String(s) => s.clone(),
                                                    other => other.to_string(),
                                                };
                                                text = text.replace(&format!("{{{}}}", arg_def.name), &repl);
                                            }
                                        }
                                    }
                                    json!({
                                        "role": msg.role,
                                        "content": {
                                            "type": msg.content.content_type,
                                            "text": text
                                        }
                                    })
                                })
                                .collect();
                            RpcOutcome::Ok(JsonRpcResponse::ok(
                                id,
                                json!({
                                    "description": p.description,
                                    "messages": messages
                                }),
                            ))
                        }
                        None => RpcOutcome::ProtocolErr(
                            StatusCode::NOT_FOUND,
                            JsonRpcResponse::err(id, ERR_METHOD_NOT_FOUND, "Prompt not found"),
                        ),
                    },
                    EndpointTarget::ProxyServer(ms) => {
                        match call_proxy_upstream(state, ep, ms, rpc, &req_wrap).await {
                            Ok(mut resp) => {
                                resp.id = id;
                                if let Some(err) = &resp.error
                                    && err.code == ERR_METHOD_NOT_FOUND
                                {
                                    RpcOutcome::ProtocolErr(StatusCode::NOT_FOUND, resp)
                                } else {
                                    RpcOutcome::Ok(resp)
                                }
                            }
                            Err(_) => RpcOutcome::ProtocolErr(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                JsonRpcResponse::err(id, ERR_INTERNAL_ERROR, "Failed to fetch prompt"),
                            ),
                        }
                    }
                }
            }
        }
        _ => RpcOutcome::ProtocolErr(
            StatusCode::NOT_FOUND,
            JsonRpcResponse::err(id, ERR_METHOD_NOT_FOUND, "Method not found"),
        ),
    };

    state
        .metrics
        .mcp_requests_inflight
        .with_label_values(&[rpc.method.as_str()])
        .dec();
    state
        .metrics
        .mcp_requests_total
        .with_label_values(&[rpc.method.as_str()])
        .inc();
    state
        .metrics
        .mcp_request_duration_seconds
        .with_label_values(&[rpc.method.as_str()])
        .observe(mcp_started.elapsed().as_secs_f64());

    outcome
}

fn proxy_server_key(ep: &ResolvedEndpoint, ms: &mcp_config::mcp::MCPServerConfig) -> String {
    format!(
        "{}:{}:{}:{}",
        ep.tenant,
        ep.config_name,
        ms.name,
        ms.upstream_fingerprint()
    )
}

async fn resolve_service_instructions(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    req_wrap: &RequestWrapper,
) -> Option<String> {
    match &ep.target {
        EndpointTarget::RestServer { server, .. } => server
            .instructions
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
        EndpointTarget::ProxyServer(ms) => {
            let configured = ms
                .instructions
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let append_mode = ms
                .instructions_mode
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("append"));
            if configured.is_some() && !append_mode {
                return configured.map(ToOwned::to_owned);
            }
            let upstream = fetch_upstream_instructions(state, ep, ms, req_wrap).await;
            if append_mode {
                match (upstream, configured) {
                    (Some(up), Some(cfg)) => Some(format!("{up}\n\n{cfg}")),
                    (Some(up), None) => Some(up),
                    (None, Some(cfg)) => Some(cfg.to_string()),
                    (None, None) => None,
                }
            } else {
                upstream
            }
        }
    }
}

async fn fetch_upstream_instructions(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    ms: &mcp_config::mcp::MCPServerConfig,
    req_wrap: &RequestWrapper,
) -> Option<String> {
    if ms.server_type == "stdio" {
        state
            .stdio
            .upstream_init_instructions(ms, Some(req_wrap))
            .await
            .ok()
            .flatten()
    } else {
        let url = ms.url.as_deref()?;
        let key = proxy_server_key(ep, ms);
        let opts = ProxyUpstreamOptions {
            server_config: Some(&ms.config),
            configured_headers: Some(&ms.headers),
            proxy: ms.proxy.as_ref(),
        };
        state
            .executor
            .upstream_init_instructions(&ms.server_type, &key, url, Some(req_wrap), &opts)
            .await
            .ok()
            .flatten()
    }
}

async fn call_proxy_upstream(
    state: &GatewayAppState,
    ep: &ResolvedEndpoint,
    ms: &mcp_config::mcp::MCPServerConfig,
    rpc: &JsonRpcRequest,
    req_wrap: &RequestWrapper,
) -> Result<JsonRpcResponse, crate::error::CoreError> {
    let key = proxy_server_key(ep, ms);
    if ms.server_type == "stdio" {
        state.stdio.call_with_request(ms, rpc, Some(req_wrap)).await
    } else {
        let url = ms
            .url
            .as_deref()
            .ok_or_else(|| crate::error::CoreError::Internal("proxy server missing url".into()))?;
        let opts = ProxyUpstreamOptions {
            server_config: Some(&ms.config),
            configured_headers: Some(&ms.headers),
            proxy: ms.proxy.as_ref(),
        };
        if ms.server_type == "sse" {
            state
                .executor
                .proxy_mcp_sse_with_options(&key, url, rpc, Some(req_wrap), &opts)
                .await
        } else {
            state
                .executor
                .proxy_mcp_streamable_with_options(&key, url, rpc, Some(req_wrap), &opts)
                .await
        }
    }
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get("authorization")?.to_str().ok()?.trim();
    if raw.len() > 7 && raw[..7].eq_ignore_ascii_case("bearer ") {
        let tok = raw[7..].trim();
        if !tok.is_empty() {
            return Some(tok);
        }
    }
    None
}

fn unauthorized_response(
    realm: &str,
    description: &str,
    cors: Option<&CORSConfig>,
    req_origin: Option<&str>,
) -> Response {
    let mut r = (
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": "invalid_token",
            "error_description": description
        })),
    )
        .into_response();
    let safe_desc = description.replace('"', "'");
    if let Ok(hv) = HeaderValue::from_str(&format!(
        "Bearer realm=\"{realm}\", error=\"invalid_token\", error_description=\"{safe_desc}\""
    )) {
        r.headers_mut().insert(axum::http::header::WWW_AUTHENTICATE, hv);
    }
    apply_cors(r.headers_mut(), cors, req_origin);
    r
}

fn extract_query_param(query: Option<&str>, key: &str) -> Option<String> {
    let q = query?;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn build_request_wrapper_with_jwt(
    headers: &HeaderMap,
    query: Option<&str>,
    jwt_claims: Option<BTreeMap<String, Value>>,
) -> RequestWrapper {
    let mut wrap = RequestWrapper::default();
    for (k, v) in headers {
        if let Ok(val) = v.to_str() {
            wrap.insert_header(k.as_str(), val.to_string());
            if k.as_str().eq_ignore_ascii_case("cookie") {
                for pair in val.split(';') {
                    if let Some((ck, cv)) = pair.trim().split_once('=') {
                        wrap.cookies.insert(ck.trim().to_string(), cv.trim().to_string());
                    }
                }
            }
        }
    }
    if let Some(q) = query {
        for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
            wrap.query.insert(k.into_owned(), v.into_owned());
        }
    }
    if let Some(claims) = jwt_claims {
        wrap.claims = claims;
        wrap.jwt_verified = true;
    }
    wrap
}

fn apply_cors(headers: &mut HeaderMap, cors: Option<&CORSConfig>, req_origin: Option<&str>) {
    let Some(cors) = cors else {
        return;
    };
    if !cors.allow_origins.is_empty() {
        let matched_origin = if cors.allow_origins.iter().any(|o| o == "*") {
            Some(req_origin.unwrap_or("*").to_string())
        } else if let Some(origin) = req_origin
            && cors.allow_origins.iter().any(|o| o == origin)
        {
            Some(origin.to_string())
        } else {
            None
        };
        if let Some(val) = matched_origin
            && let Ok(hv) = HeaderValue::from_str(&val)
        {
            headers.insert(HeaderName::from_static("access-control-allow-origin"), hv);
            if val != "*" {
                headers.insert(
                    HeaderName::from_static("vary"),
                    HeaderValue::from_static("Origin"),
                );
            }
        }
    }
    if !cors.allow_methods.is_empty()
        && let Ok(hv) = HeaderValue::from_str(&cors.allow_methods.join(", "))
    {
        headers.insert(HeaderName::from_static("access-control-allow-methods"), hv);
    }
    if !cors.allow_headers.is_empty()
        && let Ok(hv) = HeaderValue::from_str(&cors.allow_headers.join(", "))
    {
        headers.insert(HeaderName::from_static("access-control-allow-headers"), hv);
    }
    if !cors.expose_headers.is_empty()
        && let Ok(hv) = HeaderValue::from_str(&cors.expose_headers.join(", "))
    {
        headers.insert(HeaderName::from_static("access-control-expose-headers"), hv);
    }
    if cors.allow_credentials {
        headers.insert(
            HeaderName::from_static("access-control-allow-credentials"),
            HeaderValue::from_static("true"),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcp_config::mcp::{AuthConfig, MCPConfig, RouterConfig, ServerConfig, ToolConfig};
    use mcp_store::state::{HotState, StateSnapshot};
    use mcp_store::tenant_auth::TenantAuthState;
    use serde_json::json;
    use std::collections::HashMap;
    use tokio::net::TcpListener;

    use crate::acl::InternalNetworkAcl;
    use crate::executor::HttpExecutor;

    #[tokio::test]
    async fn router_without_auth_does_not_enforce_tenant_jwt_secret() {
        let mut secrets = HashMap::new();
        secrets.insert("tenant-a".to_string(), "super-secret-key".to_string());
        let tenant_auth = TenantAuthState::new(secrets);

        let cfg = MCPConfig {
            name: "svc".into(),
            tenant: "tenant-a".into(),
            routers: vec![
                RouterConfig {
                    server: "srv".into(),
                    prefix: "/ta/noauth".into(),
                    sse_prefix: None,
                    cors: None,
                    auth: None,
                },
                RouterConfig {
                    server: "srv".into(),
                    prefix: "/ta/jwt".into(),
                    sse_prefix: None,
                    cors: None,
                    auth: Some(AuthConfig {
                        mode: "jwt".into(),
                        ..Default::default()
                    }),
                },
            ],
            servers: vec![ServerConfig {
                name: "srv".into(),
                description: String::new(),
                version: String::new(),
                allowed_tools: vec!["t1".into()],
                config: BTreeMap::new(),
                ..Default::default()
            }],
            tools: vec![ToolConfig {
                name: "t1".into(),
                method: "GET".into(),
                endpoint: "http://127.0.0.1:1/unreachable".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let hot = HotState::new(StateSnapshot::build(&[cfg]));
        let state = GatewayAppState::new(hot, HttpExecutor::new(InternalNetworkAcl::disabled()).unwrap())
            .with_tenant_auth(tenant_auth);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, gateway_router(state)).await;
        });

        let base = format!("http://{addr}");
        let client = reqwest::Client::new();
        let init_body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }
        });
        let call_body = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "t1", "arguments": {} }
        });

        // Initialize anonymous session on /ta/noauth (auth: None, even though tenant-a has a JWT secret)
        let init_resp = client
            .post(format!("{base}/ta/noauth/mcp"))
            .header("accept", "application/json, text/event-stream")
            .json(&init_body)
            .send()
            .await
            .unwrap();
        assert_eq!(init_resp.status(), 200);
        let sid_noauth = init_resp
            .headers()
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        // tools/call on auth: None route WITHOUT token must NOT return 401
        let resp_noauth = client
            .post(format!("{base}/ta/noauth/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid_noauth)
            .json(&call_body)
            .send()
            .await
            .unwrap();
        assert_ne!(resp_noauth.status().as_u16(), 401);

        // tools/call on auth.mode: jwt route WITHOUT token MUST return 401
        let init_jwt_resp = client
            .post(format!("{base}/ta/jwt/mcp"))
            .header("accept", "application/json, text/event-stream")
            .json(&init_body)
            .send()
            .await
            .unwrap();
        assert_eq!(init_jwt_resp.status(), 200);
        let sid_jwt = init_jwt_resp
            .headers()
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        let resp_jwt = client
            .post(format!("{base}/ta/jwt/mcp"))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-session-id", &sid_jwt)
            .json(&call_body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp_jwt.status().as_u16(), 401);
    }
}
