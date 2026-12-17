use std::collections::HashMap;
use std::sync::Arc;

use axum::Form;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::Utc;
use mcp_config::app::RedisCommonConfig;
use mcp_config::mcp::CORSConfig;
use mcp_store::redis_client::UniversalRedis;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;
use uuid::Uuid;

/// OAuth2 client record 1:1 wire-compatible with `unla/internal/auth/storage/store.go:Client`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub client_name: String,
    #[serde(default)]
    pub redirect_uris: Vec<String>,
    #[serde(default)]
    pub grant_types: Vec<String>,
    #[serde(default)]
    pub response_types: Vec<String>,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub token_endpoint_auth_method: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Deserializes Unla's `scope` field accepting either `[]string` (Go Unla native) or space-delimited `string`.
fn deserialize_scope_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = serde_json::Value::deserialize(deserializer)?;
    match val {
        serde_json::Value::Array(arr) => Ok(arr
            .into_iter()
            .filter_map(|v| {
                v.as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
            })
            .collect()),
        serde_json::Value::String(s) => Ok(s.split_whitespace().map(ToOwned::to_owned).collect()),
        _ => Ok(Vec::new()),
    }
}

fn split_scope_vec(scope: &str) -> Vec<String> {
    scope.split_whitespace().map(ToOwned::to_owned).collect()
}

/// Authorization code record 1:1 wire-compatible with `unla/internal/auth/storage/store.go:AuthorizationCode`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthorizationCode {
    #[serde(default)]
    pub code: String,
    pub client_id: String,
    pub redirect_uri: String,
    #[serde(default, deserialize_with = "deserialize_scope_vec")]
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code_challenge: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub code_challenge_method: String,
    pub expires_at: i64,
    #[serde(default)]
    pub created_at: i64,
}

/// Token record 1:1 wire-compatible with `unla/internal/auth/storage/store.go:Token`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthTokenRecord {
    #[serde(default)]
    pub access_token: String,
    #[serde(default = "default_bearer_type")]
    pub token_type: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refresh_token: String,
    pub client_id: String,
    #[serde(default, deserialize_with = "deserialize_scope_vec")]
    pub scope: Vec<String>,
    pub expires_at: i64,
    #[serde(default)]
    pub created_at: i64,
}

fn default_bearer_type() -> String {
    "Bearer".to_string()
}

#[derive(Default)]
struct OAuthInner {
    clients: HashMap<String, OAuthClient>,
    codes: HashMap<String, AuthorizationCode>,
    tokens: HashMap<String, OAuthTokenRecord>,
    refresh_tokens: HashMap<String, OAuthTokenRecord>,
}

/// Built-in OAuth 2.0 pre-authentication server matching `unla/internal/auth/oauth.go` & `unla/internal/core/auth.go`.
/// Supports Dynamic Client Registration, Authorization Code + PKCE (`S256` & `plain`),
/// Client Credentials, Refresh Token, Token Revocation, and RFC 8414 Metadata.
#[derive(Clone, Default)]
pub struct OAuthStore {
    inner: Arc<RwLock<OAuthInner>>,
    redis: Option<UniversalRedis>,
}

impl OAuthStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_redis_config(cfg: &RedisCommonConfig) -> Result<Self, String> {
        let client = UniversalRedis::from_config(cfg)?;
        Ok(Self {
            inner: Arc::new(RwLock::new(OAuthInner::default())),
            redis: Some(client),
        })
    }

    pub fn with_redis(redis_url: &str) -> Result<Self, String> {
        let client = UniversalRedis::from_url(redis_url)?;
        Ok(Self {
            inner: Arc::new(RwLock::new(OAuthInner::default())),
            redis: Some(client),
        })
    }

    pub async fn ping_backend(&self) -> Result<(), String> {
        if let Some(rc) = &self.redis {
            rc.ping().await?;
        }
        Ok(())
    }

    pub async fn verify_bearer(&self, token: &str) -> bool {
        let now = Utc::now().timestamp();
        if let Some(rc) = &self.redis {
            if let Ok(Some(raw)) = rc.get_string(&format!("oauth:token:{token}")).await {
                if let Ok(rec) = serde_json::from_str::<OAuthTokenRecord>(&raw) {
                    return !rec.token_type.eq_ignore_ascii_case("refresh_token") && rec.expires_at > now;
                }
                return true;
            }
            return false;
        }
        let guard = self.inner.read().await;
        if let Some(rec) = guard.tokens.get(token) {
            return rec.expires_at > now;
        }
        false
    }

    async fn save_client(&self, client: OAuthClient) {
        if let Some(rc) = &self.redis {
            if let Ok(json) = serde_json::to_string(&client) {
                let _ = rc
                    .set_string(&format!("oauth:client:{}", client.client_id), &json, None)
                    .await;
            }
            return;
        }
        self.inner
            .write()
            .await
            .clients
            .insert(client.client_id.clone(), client);
    }

    async fn get_client(&self, client_id: &str) -> Option<OAuthClient> {
        if let Some(rc) = &self.redis {
            if let Ok(Some(raw)) = rc.get_string(&format!("oauth:client:{client_id}")).await
                && let Ok(c) = serde_json::from_str::<OAuthClient>(&raw)
            {
                return Some(c);
            }
            return None;
        }
        self.inner.read().await.clients.get(client_id).cloned()
    }

    async fn save_code(&self, code: String, rec: AuthorizationCode) {
        if let Some(rc) = &self.redis {
            if let Ok(json) = serde_json::to_string(&rec) {
                let _ = rc
                    .set_string(&format!("oauth:code:{code}"), &json, Some(600))
                    .await;
            }
            return;
        }
        self.inner.write().await.codes.insert(code, rec);
    }

    async fn take_code(&self, code: &str) -> Option<AuthorizationCode> {
        if let Some(rc) = &self.redis {
            let key = format!("oauth:code:{code}");
            if let Ok(Some(raw)) = rc.get_string(&key).await {
                let _ = rc.del(&key).await;
                if let Ok(rec) = serde_json::from_str::<AuthorizationCode>(&raw) {
                    return Some(rec);
                }
            }
            return None;
        }
        self.inner.write().await.codes.remove(code)
    }

    async fn save_token(&self, token: String, rec: OAuthTokenRecord) {
        if let Some(rc) = &self.redis {
            if let Ok(json) = serde_json::to_string(&rec) {
                let ttl = (rec.expires_at - Utc::now().timestamp()).max(1) as u64;
                let _ = rc
                    .set_string(&format!("oauth:token:{token}"), &json, Some(ttl))
                    .await;
            }
            return;
        }
        self.inner.write().await.tokens.insert(token, rec);
    }

    async fn save_refresh_token(&self, token: String, rec: OAuthTokenRecord) {
        if let Some(rc) = &self.redis {
            if let Ok(json) = serde_json::to_string(&rec) {
                let ttl = (rec.expires_at - Utc::now().timestamp()).max(1) as u64;
                let _ = rc
                    .set_string(&format!("oauth:token:{token}"), &json, Some(ttl))
                    .await;
            }
            return;
        }
        self.inner.write().await.refresh_tokens.insert(token, rec);
    }

    async fn get_refresh_token(&self, token: &str) -> Option<OAuthTokenRecord> {
        if let Some(rc) = &self.redis {
            if let Ok(Some(raw)) = rc.get_string(&format!("oauth:token:{token}")).await
                && let Ok(rec) = serde_json::from_str::<OAuthTokenRecord>(&raw)
                && (rec.token_type.eq_ignore_ascii_case("refresh_token") || rec.refresh_token == token)
            {
                return Some(rec);
            }
            return None;
        }
        self.inner.read().await.refresh_tokens.get(token).cloned()
    }

    async fn delete_token(&self, token: &str) -> bool {
        if let Some(rc) = &self.redis {
            return rc.del(&format!("oauth:token:{token}")).await.unwrap_or(0) > 0;
        }
        let mut g = self.inner.write().await;
        g.tokens.remove(token).is_some() || g.refresh_tokens.remove(token).is_some()
    }
}

pub fn oauth_router(store: OAuthStore, issuer: String) -> Router {
    oauth_router_with_cors(store, issuer, None)
}

pub fn oauth_router_with_cors(store: OAuthStore, issuer: String, cors: Option<CORSConfig>) -> Router {
    let state = OAuthState { store, issuer };
    let mut router = Router::new()
        .route("/.well-known/oauth-authorization-server", get(metadata))
        .route("/authorize", get(authorize_page).post(authorize_post))
        .route("/token", post(token_exchange))
        .route("/register", post(register_client))
        .route("/revoke", post(revoke_token))
        .route("/oauth/authorize", get(authorize_page).post(authorize_post))
        .route("/oauth/token", post(token_exchange))
        .route("/oauth/register", post(register_client))
        .route("/oauth/revoke", post(revoke_token))
        .with_state(state);

    if let Some(cors_cfg) = cors {
        router = router.layer(middleware::from_fn(move |req: Request, next: Next| {
            let cors_cfg = cors_cfg.clone();
            async move {
                let origin = req
                    .headers()
                    .get("origin")
                    .and_then(|v| v.to_str().ok())
                    .map(ToOwned::to_owned);
                let mut resp = if req.method() == Method::OPTIONS {
                    StatusCode::NO_CONTENT.into_response()
                } else {
                    next.run(req).await
                };
                if let Some(orig) = origin {
                    let allowed = cors_cfg.allow_origins.iter().any(|o| o == "*" || o == &orig);
                    if allowed && let Ok(hv) = HeaderValue::from_str(&orig) {
                        resp.headers_mut()
                            .insert(HeaderName::from_static("access-control-allow-origin"), hv);
                    }
                }
                if !cors_cfg.allow_methods.is_empty()
                    && let Ok(hv) = HeaderValue::from_str(&cors_cfg.allow_methods.join(", "))
                {
                    resp.headers_mut()
                        .insert(HeaderName::from_static("access-control-allow-methods"), hv);
                }
                if !cors_cfg.allow_headers.is_empty()
                    && let Ok(hv) = HeaderValue::from_str(&cors_cfg.allow_headers.join(", "))
                {
                    resp.headers_mut()
                        .insert(HeaderName::from_static("access-control-allow-headers"), hv);
                }
                if cors_cfg.allow_credentials {
                    resp.headers_mut().insert(
                        HeaderName::from_static("access-control-allow-credentials"),
                        HeaderValue::from_static("true"),
                    );
                }
                resp
            }
        }));
    }
    router
}

#[derive(Clone)]
struct OAuthState {
    store: OAuthStore,
    issuer: String,
}

fn oauth_error(status: StatusCode, err_type: &str, desc: &str, code: &str) -> Response {
    (
        status,
        Json(json!({
            "error": err_type,
            "error_description": desc,
            "error_uri": "",
            "error_code": code,
        })),
    )
        .into_response()
}

async fn metadata(State(st): State<OAuthState>, headers: HeaderMap) -> Json<serde_json::Value> {
    let base_url = if let Some(host) = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        && !host.is_empty()
    {
        let scheme = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.is_empty())
            .unwrap_or("http");
        format!("{scheme}://{host}")
    } else {
        st.issuer.trim_end_matches('/').to_string()
    };
    Json(json!({
        "issuer": base_url,
        "authorization_endpoint": format!("{base_url}/authorize"),
        "token_endpoint": format!("{base_url}/token"),
        "registration_endpoint": format!("{base_url}/register"),
        "revocation_endpoint": format!("{base_url}/revoke"),
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post", "none"],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["plain", "S256"],
        "scopes_supported": ["openid", "profile", "email"]
    }))
}

#[derive(Deserialize)]
struct AuthorizeParams {
    client_id: String,
    redirect_uri: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    response_type: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    code_challenge: String,
    #[serde(default)]
    code_challenge_method: String,
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn is_valid_redirect_uri(uri: &str, registered: &[String]) -> bool {
    if registered.is_empty() {
        return !uri.is_empty() && (uri.starts_with("http://") || uri.starts_with("https://"));
    }
    // Strict exact match per RFC 6749 §3.1.2.3 to prevent open-redirect prefix bypasses.
    registered.iter().any(|allowed| uri == allowed)
}

async fn authorize_page(axum::extract::Query(q): axum::extract::Query<AuthorizeParams>) -> Html<String> {
    Html(format!(
        "<html><body><h3>Authorize {}</h3><form method=\"POST\" action=\"/oauth/authorize\">\
         <input type=\"hidden\" name=\"client_id\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"redirect_uri\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"state\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"response_type\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"scope\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"code_challenge\" value=\"{}\"/>\
         <input type=\"hidden\" name=\"code_challenge_method\" value=\"{}\"/>\
         <button type=\"submit\">Approve</button></form></body></html>",
        html_escape(&q.client_id),
        html_escape(&q.client_id),
        html_escape(&q.redirect_uri),
        html_escape(&q.state),
        html_escape(&q.response_type),
        html_escape(&q.scope),
        html_escape(&q.code_challenge),
        html_escape(&q.code_challenge_method),
    ))
}

async fn authorize_post(State(st): State<OAuthState>, Form(form): Form<AuthorizeParams>) -> Response {
    if form.client_id.is_empty() || form.redirect_uri.is_empty() || form.response_type.is_empty() {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "missing required parameters",
            "",
        );
    }
    if form.response_type != "code" {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "unsupported response_type",
            "",
        );
    }
    let Some(client) = st.store.get_client(&form.client_id).await else {
        return oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "unknown client_id",
            "",
        );
    };
    if !is_valid_redirect_uri(&form.redirect_uri, &client.redirect_uris) {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "invalid redirect_uri",
            "invalid_redirect_uri",
        );
    }
    if !form.code_challenge.is_empty()
        && form.code_challenge_method != "S256"
        && form.code_challenge_method != "plain"
    {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "unsupported code_challenge_method",
            "",
        );
    }

    let now = Utc::now().timestamp();
    let code = Uuid::new_v4().to_string();
    let rec = AuthorizationCode {
        code: code.clone(),
        client_id: form.client_id,
        redirect_uri: form.redirect_uri.clone(),
        scope: split_scope_vec(&form.scope),
        code_challenge: form.code_challenge,
        code_challenge_method: form.code_challenge_method,
        expires_at: now + 600,
        created_at: now,
    };
    st.store.save_code(code.clone(), rec).await;

    let sep = if form.redirect_uri.contains('?') { '&' } else { '?' };
    let mut loc = format!("{}{sep}code={code}", form.redirect_uri);
    if !form.state.is_empty() {
        let encoded_state: String = url::form_urlencoded::byte_serialize(form.state.as_bytes()).collect();
        loc.push_str(&format!("&state={encoded_state}"));
    }
    Redirect::to(&loc).into_response()
}

fn verify_pkce(challenge: &str, method: &str, verifier: &str) -> bool {
    if challenge.is_empty() {
        return true;
    }
    if verifier.is_empty() {
        return false;
    }
    match method {
        "S256" => {
            let hash = Sha256::digest(verifier.as_bytes());
            URL_SAFE_NO_PAD.encode(hash) == challenge
        }
        "plain" | "" => verifier == challenge,
        _ => false,
    }
}

#[derive(Deserialize)]
struct TokenParams {
    grant_type: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    redirect_uri: String,
    #[serde(default)]
    code_verifier: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    scope: String,
}

fn parse_basic_auth(headers: &HeaderMap) -> Option<(String, String)> {
    let raw = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())?;
    let encoded = raw
        .strip_prefix("Basic ")
        .or_else(|| raw.strip_prefix("basic "))?;
    let bytes = STANDARD.decode(encoded.trim().as_bytes()).ok()?;
    let decoded = String::from_utf8(bytes).ok()?;
    let (id, secret) = decoded.split_once(':')?;
    Some((id.to_string(), secret.to_string()))
}

async fn token_exchange(
    State(st): State<OAuthState>,
    headers: HeaderMap,
    Form(mut form): Form<TokenParams>,
) -> Response {
    if form.client_id.is_empty()
        && let Some((bid, bsec)) = parse_basic_auth(&headers)
    {
        form.client_id = bid;
        if form.client_secret.is_empty() {
            form.client_secret = bsec;
        }
    }

    // Match `unla/internal/auth/oauth.go:160-169`: validate client credentials before dispatching grant type.
    let Some(client) = st.store.get_client(&form.client_id).await else {
        return oauth_error(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client", "");
    };
    if client.token_endpoint_auth_method != "none" && client.client_secret != form.client_secret {
        return oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "invalid client secret",
            "",
        );
    }

    let now = Utc::now().timestamp();
    let (client_id, scope, existing_refresh) = match form.grant_type.as_str() {
        "authorization_code" => {
            let Some(auth_code) = st.store.take_code(&form.code).await else {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_grant",
                    "invalid authorization code",
                    "invalid_code",
                );
            };
            if auth_code.expires_at <= now {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_grant",
                    "authorization code expired",
                    "code_expired",
                );
            }
            if auth_code.client_id != client.client_id {
                return oauth_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_client",
                    "client_id mismatch",
                    "",
                );
            }
            if auth_code.redirect_uri != form.redirect_uri {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "redirect_uri mismatch",
                    "",
                );
            }
            if !auth_code.code_challenge.is_empty() {
                if form.code_verifier.is_empty() {
                    return oauth_error(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "missing code_verifier",
                        "",
                    );
                }
                if !verify_pkce(
                    &auth_code.code_challenge,
                    &auth_code.code_challenge_method,
                    &form.code_verifier,
                ) {
                    return oauth_error(
                        StatusCode::BAD_REQUEST,
                        "invalid_grant",
                        "invalid code_verifier",
                        "",
                    );
                }
            }
            (auth_code.client_id, auth_code.scope.join(" "), None)
        }
        "refresh_token" => {
            let Some(rt) = st.store.get_refresh_token(&form.refresh_token).await else {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_grant",
                    "invalid refresh_token",
                    "",
                );
            };
            if rt.expires_at <= now {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_grant",
                    "refresh_token expired",
                    "",
                );
            }
            if rt.client_id != client.client_id {
                return oauth_error(
                    StatusCode::UNAUTHORIZED,
                    "invalid_client",
                    "client_id mismatch",
                    "",
                );
            }
            (rt.client_id, rt.scope.join(" "), Some(form.refresh_token.clone()))
        }
        "client_credentials" => {
            let scope = if form.scope.is_empty() {
                client.scope.clone()
            } else {
                form.scope.clone()
            };
            (client.client_id.clone(), scope, None)
        }
        _ => {
            return oauth_error(
                StatusCode::BAD_REQUEST,
                "unsupported_grant_type",
                "unsupported grant_type",
                "",
            );
        }
    };

    let access_token = Uuid::new_v4().to_string();
    let refresh_token = existing_refresh.unwrap_or_else(|| Uuid::new_v4().to_string());
    let scope_vec = split_scope_vec(&scope);
    st.store
        .save_token(
            access_token.clone(),
            OAuthTokenRecord {
                access_token: access_token.clone(),
                token_type: "Bearer".into(),
                refresh_token: refresh_token.clone(),
                client_id: client_id.clone(),
                scope: scope_vec.clone(),
                expires_at: now + 3600,
                created_at: now,
            },
        )
        .await;
    st.store
        .save_refresh_token(
            refresh_token.clone(),
            OAuthTokenRecord {
                access_token: refresh_token.clone(),
                token_type: "refresh_token".into(),
                refresh_token: refresh_token.clone(),
                client_id,
                scope: scope_vec,
                expires_at: now + 86_400 * 30,
                created_at: now,
            },
        )
        .await;

    let mut body = json!({
        "access_token": access_token,
        "token_type": "Bearer",
        "expires_in": 3600,
        "refresh_token": refresh_token
    });
    if !scope.is_empty() {
        body["scope"] = json!(scope);
    }
    Json(body).into_response()
}

#[derive(Deserialize)]
struct RegisterRequest {
    #[serde(default)]
    client_name: String,
    #[serde(default)]
    redirect_uris: Vec<String>,
    #[serde(default)]
    grant_types: Vec<String>,
    #[serde(default)]
    response_types: Vec<String>,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    token_endpoint_auth_method: String,
}

async fn register_client(State(st): State<OAuthState>, Json(req): Json<RegisterRequest>) -> Response {
    if req.redirect_uris.is_empty() {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "redirect_uris is required",
            "",
        );
    }
    let now = Utc::now().timestamp();
    let client = OAuthClient {
        client_id: Uuid::new_v4().to_string(),
        client_secret: Uuid::new_v4().to_string(),
        client_name: req.client_name,
        redirect_uris: req.redirect_uris,
        grant_types: if req.grant_types.is_empty() {
            vec!["authorization_code".into(), "refresh_token".into()]
        } else {
            req.grant_types
        },
        response_types: if req.response_types.is_empty() {
            vec!["code".into()]
        } else {
            req.response_types
        },
        scope: if req.scope.is_empty() {
            "openid profile email".into()
        } else {
            req.scope
        },
        token_endpoint_auth_method: if req.token_endpoint_auth_method.is_empty() {
            "client_secret_basic".into()
        } else {
            req.token_endpoint_auth_method
        },
        created_at: now,
        updated_at: now,
    };
    st.store.save_client(client.clone()).await;
    (StatusCode::CREATED, Json(client)).into_response()
}

#[derive(Deserialize)]
struct RevokeRequest {
    token: String,
}

async fn revoke_token(State(st): State<OAuthState>, Form(form): Form<RevokeRequest>) -> Response {
    if !st.store.delete_token(&form.token).await {
        return oauth_error(StatusCode::BAD_REQUEST, "invalid_grant", "token not found", "");
    }
    StatusCode::OK.into_response()
}
