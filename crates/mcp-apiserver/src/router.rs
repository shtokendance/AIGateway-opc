use std::collections::HashSet;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use mcp_config::mcp::{
    MCPConfig, MCPServerConfig, merge_configs, normalize_router_prefix, validate_mcp_configs,
};
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::stdio::StdioPool;
use mcp_store::notifier::ReloadNotifier;
use mcp_store::state::HotState;
use mcp_store::store::ConfigStore;
use mcp_store::tenant_auth::TenantAuthState;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth_store::{AuthFailure, AuthStore, TenantRecord};
use crate::capabilities::CapabilitiesCache;
use crate::chat_store::ChatStore;
use crate::i18n::Lang;
use crate::jwt::{JwtClaims, JwtService};
use crate::openapi::{
    OpenApiImportOptions, extract_openapi_metadata, import_openapi_spec_with_options, url_safe_slug,
};

#[derive(Clone)]
pub struct ApiState {
    pub store: Arc<dyn ConfigStore>,
    pub hot_state: HotState,
    pub tenant_auth: TenantAuthState,
    pub auth: AuthStore,
    pub jwt: JwtService,
    pub chat: ChatStore,
    pub runtime_cfg: RuntimeWebConfig,
    pub capabilities: Option<CapabilitiesCache>,
    pub notifier: Option<Arc<dyn ReloadNotifier>>,
}

#[derive(Debug, Clone)]
pub struct RuntimeWebConfig {
    pub title: String,
    pub logo: String,
    pub logo_dark: String,
    pub api_base_url: String,
    pub ws_base_url: String,
    pub mcp_gateway_base_url: String,
    pub direct_mcp_gateway_modifier: String,
    pub gateway_service_base_url: String,
    pub base_url: String,
    pub debug_mode: bool,
    pub enable_experimental: bool,
    pub llm_config_admin_only: bool,
    pub version: String,
}

impl Default for RuntimeWebConfig {
    fn default() -> Self {
        Self {
            title: "OPC-AI-GATEWAY".into(),
            logo: "/logo.png".into(),
            logo_dark: "/logo-dark.png".into(),
            api_base_url: "/api".into(),
            ws_base_url: "/api/ws".into(),
            mcp_gateway_base_url: String::new(),
            direct_mcp_gateway_modifier: ":5235".into(),
            gateway_service_base_url: "http://localhost:5235".into(),
            base_url: "/".into(),
            debug_mode: false,
            enable_experimental: false,
            llm_config_admin_only: false,
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

pub fn apiserver_router(state: ApiState) -> Router {
    let admin_users = Router::new()
        .route("/", get(list_users).post(create_user).put(update_user))
        .route("/tenants", put(update_user_tenants))
        .route_layer(middleware::from_fn(require_admin));

    let protected = Router::new()
        .route("/auth/change-password", post(change_password))
        .route("/auth/user", get(get_current_user))
        .route("/auth/user/info", get(get_user_info))
        .route("/system/stats", get(crate::system_stats::get_system_stats))
        .nest("/auth/users", admin_users)
        .route("/auth/users/{username}", get(get_user).delete(delete_user))
        .route(
            "/auth/tenants",
            get(list_tenants).post(create_tenant).put(update_tenant),
        )
        .route("/auth/tenants/{name}", get(get_tenant).delete(delete_tenant))
        .route(
            "/mcp/configs",
            get(list_configs).post(create_config).put(update_config),
        )
        .route("/mcp/configs/{tenant}/{name}", delete(delete_config))
        .route("/mcp/configs/sync", post(sync_configs))
        .route("/mcp/configs/normalize-yaml", post(normalize_config_yaml))
        .route("/mcp/configs/names", get(list_config_names))
        .route("/mcp/configs/versions", get(list_config_versions))
        .route(
            "/mcp/configs/{tenant}/{name}/versions",
            delete(clear_config_history),
        )
        .route(
            "/mcp/configs/{tenant}/{name}/versions/{version}/active",
            post(activate_config_version),
        )
        .route("/mcp/capabilities/{tenant}/{name}", get(get_capabilities))
        .route("/mcp/servers/probe", post(probe_mcp_server))
        .route("/openapi/preview", post(preview_openapi))
        .route("/openapi/import", post(import_openapi))
        .route("/chat/sessions", get(list_chat_sessions))
        .route("/chat/sessions/{id}", delete(delete_chat_session))
        .route("/chat/sessions/{id}/title", put(update_chat_title))
        .route("/chat/sessions/{id}/messages", get(get_chat_messages))
        .route("/chat/messages", post(post_chat_message))
        .route(
            "/chat/systemprompt",
            get(get_system_prompt).put(put_system_prompt),
        )
        .route_layer(middleware::from_fn_with_state(state.clone(), require_jwt));

    let public = Router::new()
        .route("/runtime-config", get(runtime_config))
        .route("/auth/login", post(login))
        .route("/auth/oauth/providers", get(oauth_providers));

    Router::new()
        .nest("/api", public.merge(protected))
        .with_state(state)
}

fn forbidden(msg: impl AsRef<str>) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "error": msg.as_ref() }))).into_response()
}

async fn require_admin(req: Request, next: Next) -> Response {
    let lang = Lang::from_headers(req.headers());
    let is_admin = req
        .extensions()
        .get::<JwtClaims>()
        .is_some_and(|c| c.role == "admin");
    if !is_admin {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    next.run(req).await
}

async fn require_jwt(State(st): State<ApiState>, mut req: Request, next: Next) -> Response {
    let lang = Lang::from_headers(req.headers());
    let token = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));
    let Some(tok) = token else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": lang.msg("ErrorUnauthorized") })),
        )
            .into_response();
    };
    match st.jwt.verify(tok) {
        Ok(claims) => {
            req.extensions_mut().insert(claims);
            next.run(req).await
        }
        Err(_) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": lang.msg("ErrorInvalidToken") })),
        )
            .into_response(),
    }
}

/// Resolve the set of tenant names accessible to `claims` (`None` means unrestricted admin).
async fn allowed_tenants_for(st: &ApiState, claims: &JwtClaims) -> Option<HashSet<String>> {
    if claims.role == "admin" {
        return None;
    }
    let user = st.auth.get_user(&claims.username).await?;
    Some(user.tenants.into_iter().collect())
}

/// Validate tenant existence, user tenant membership, and router prefixes within `tenant.prefix`
/// (matching `unla/internal/apiserver/handler/mcp.go:checkTenantPermission`).
async fn check_tenant_permission(
    st: &ApiState,
    claims: &JwtClaims,
    tenant_name: &str,
    cfg: Option<&MCPConfig>,
    lang: Lang,
) -> Result<TenantRecord, (StatusCode, String)> {
    let resolved_tenant = if tenant_name.trim().is_empty() {
        "default"
    } else {
        tenant_name.trim()
    };
    let Some(tenant) = st.auth.get_tenant(resolved_tenant).await else {
        return Err((
            StatusCode::NOT_FOUND,
            lang.msg_with("ErrorTenantNotFound", &[("Name", resolved_tenant)]),
        ));
    };
    if !tenant.is_active {
        return Err((StatusCode::FORBIDDEN, lang.msg("ErrorTenantDisabled").into()));
    }

    if claims.role != "admin" {
        let has_access = st
            .auth
            .get_user(&claims.username)
            .await
            .is_some_and(|u| u.tenants.iter().any(|t| t == resolved_tenant));
        if !has_access {
            return Err((
                StatusCode::FORBIDDEN,
                lang.msg("ErrorTenantPermissionError").into(),
            ));
        }
    }

    if let Some(c) = cfg {
        let tenant_prefix = normalize_router_prefix(&tenant.prefix);
        for router in &c.routers {
            let rp = normalize_router_prefix(&router.prefix);
            let valid = if tenant_prefix == "/" {
                rp.starts_with('/') && rp.len() > 1
            } else {
                let required_prefix = format!("{tenant_prefix}/");
                rp == tenant_prefix || (rp.starts_with(&required_prefix) && rp.len() > required_prefix.len())
            };
            if !valid {
                return Err((StatusCode::BAD_REQUEST, lang.msg("ErrorRouterPrefixError").into()));
            }
        }
    }

    Ok(tenant)
}

async fn runtime_config(State(st): State<ApiState>) -> Json<Value> {
    Json(json!({
        "title": st.runtime_cfg.title,
        "logo": st.runtime_cfg.logo,
        "logoDark": st.runtime_cfg.logo_dark,
        "VITE_API_BASE_URL": st.runtime_cfg.api_base_url,
        "VITE_WS_BASE_URL": st.runtime_cfg.ws_base_url,
        "VITE_MCP_GATEWAY_BASE_URL": st.runtime_cfg.mcp_gateway_base_url,
        "VITE_DIRECT_MCP_GATEWAY_MODIFIER": st.runtime_cfg.direct_mcp_gateway_modifier,
        "VITE_GATEWAY_SERVICE_BASE_URL": st.runtime_cfg.gateway_service_base_url,
        "VITE_BASE_URL": st.runtime_cfg.base_url,
        "LLM_CONFIG_ADMIN_ONLY": st.runtime_cfg.llm_config_admin_only,
        "apiBaseUrl": st.runtime_cfg.api_base_url,
        "directMcpGatewayModifier": st.runtime_cfg.direct_mcp_gateway_modifier,
        "gatewayServiceBaseUrl": st.runtime_cfg.gateway_service_base_url,
        "version": st.runtime_cfg.version,
        "debugMode": st.runtime_cfg.debug_mode,
        "llmConfigAdminOnly": st.runtime_cfg.llm_config_admin_only,
        "features": { "enableExperimental": st.runtime_cfg.enable_experimental }
    }))
}

#[derive(Deserialize)]
struct LoginReq {
    username: String,
    password: String,
}

async fn login(State(st): State<ApiState>, headers: HeaderMap, Json(req): Json<LoginReq>) -> Response {
    let lang = Lang::from_headers(&headers);
    let user = match st.auth.authenticate_detailed(&req.username, &req.password).await {
        Ok(u) => u,
        Err(AuthFailure::UserDisabled) => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": lang.msg("ErrorUserDisabled") })),
            )
                .into_response();
        }
        Err(AuthFailure::InvalidCredentials) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": lang.msg("ErrorInvalidCredentials") })),
            )
                .into_response();
        }
    };
    let Ok(token) = st.jwt.issue(user.id, &user.username, &user.role) else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": lang.msg("ErrorInternalServer") })),
        )
            .into_response();
    };
    Json(json!({
        "message": lang.msg("SuccessLogin"),
        "token": token,
        "user": {
            "id": user.id,
            "username": user.username,
            "role": user.role,
        }
    }))
    .into_response()
}

async fn oauth_providers() -> Json<Value> {
    Json(json!({ "providers": {} }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordReq {
    old_password: String,
    new_password: String,
}

async fn change_password(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    match st
        .auth
        .change_password(&claims.username, &body.old_password, &body.new_password)
        .await
    {
        Ok(()) => {
            Json(json!({ "success": true, "message": lang.msg("SuccessPasswordChanged") })).into_response()
        }
        Err(e) if e.contains("old password") => (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": lang.msg("ErrorInvalidOldPassword") })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn get_current_user(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
) -> Response {
    let lang = Lang::from_headers(&headers);
    match st.auth.get_user(&claims.username).await {
        Some(u) => {
            let tenants = st.auth.resolve_user_tenants(&u).await;
            Json(json!({
                "message": lang.msg("SuccessUserWithTenants"),
                "data": {
                    "id": u.id,
                    "username": u.username,
                    "role": u.role,
                    "isActive": u.is_active,
                    "createdAt": u.created_at,
                    "updatedAt": u.updated_at,
                    "tenants": tenants,
                }
            }))
            .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

async fn get_user_info(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
) -> Response {
    let lang = Lang::from_headers(&headers);
    match st.auth.get_user(&claims.username).await {
        Some(u) => {
            let tenants = st.auth.resolve_user_tenants(&u).await;
            Json(json!({
                "message": lang.msg("SuccessUserInfo"),
                "id": u.id,
                "username": u.username,
                "role": u.role,
                "isActive": u.is_active,
                "createdAt": u.created_at,
                "updatedAt": u.updated_at,
                "tenants": tenants,
            }))
            .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

async fn list_users(State(st): State<ApiState>) -> Json<Value> {
    // Match `unla/internal/apiserver/handler/auth.go:236`: `c.JSON(http.StatusOK, users)`.
    Json(json!(st.auth.list_users().await))
}

async fn get_user(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path(username): Path<String>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" && claims.username != username {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    match st.auth.get_user(&username).await {
        Some(u) => {
            let tenants = st.auth.resolve_user_tenants(&u).await;
            Json(json!({
                "message": lang.msg("SuccessUserWithTenants"),
                "data": {
                    "id": u.id,
                    "username": u.username,
                    "role": u.role,
                    "isActive": u.is_active,
                    "createdAt": u.created_at,
                    "updatedAt": u.updated_at,
                    "tenants": tenants,
                }
            }))
            .into_response()
        }
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateUserReq {
    username: String,
    password: String,
    #[serde(default = "default_role")]
    role: String,
    #[serde(default)]
    tenants: Vec<String>,
    #[serde(default)]
    tenant_ids: Vec<u64>,
}

fn default_role() -> String {
    "normal".into()
}

async fn create_user(
    State(st): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<CreateUserReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if req.username.trim().is_empty() || req.password.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": lang.msg("ErrorUserNamePasswordRequired") })),
        )
            .into_response();
    }
    if req.role != "admin" && req.role != "normal" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "role must be 'admin' or 'normal'" })),
        )
            .into_response();
    }
    let tenants = if !req.tenant_ids.is_empty() {
        st.auth.resolve_tenant_ids(&req.tenant_ids).await
    } else {
        req.tenants
    };
    match st
        .auth
        .create_user(req.username, req.password, req.role, tenants)
        .await
    {
        Ok(u) => (
            StatusCode::CREATED,
            Json(json!({ "message": lang.msg("SuccessUserCreated"), "id": u.id, "data": u })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateUserReq {
    username: String,
    password: Option<String>,
    role: Option<String>,
    is_active: Option<bool>,
    tenant_ids: Option<Vec<u64>>,
    tenants: Option<Vec<String>>,
}

async fn update_user(
    State(st): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<UpdateUserReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if let Some(ref r) = req.role
        && !r.is_empty()
        && r != "admin"
        && r != "normal"
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "role must be 'admin' or 'normal'" })),
        )
            .into_response();
    }
    let username = req.username.clone();
    match st
        .auth
        .update_user(&username, req.password, req.role, req.is_active)
        .await
    {
        Ok(mut u) => {
            if let Some(ids) = req.tenant_ids {
                let names = st.auth.resolve_tenant_ids(&ids).await;
                if let Ok(updated) = st.auth.set_user_tenants(&username, names).await {
                    u = updated;
                }
            } else if let Some(names) = req.tenants
                && let Ok(updated) = st.auth.set_user_tenants(&username, names).await
            {
                u = updated;
            }
            Json(json!({ "message": lang.msg("SuccessUserUpdated"), "data": u })).into_response()
        }
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserTenantsReq {
    username: Option<String>,
    user_id: Option<u64>,
    #[serde(default)]
    tenants: Vec<String>,
    #[serde(default)]
    tenant_ids: Vec<u64>,
}

async fn update_user_tenants(
    State(st): State<ApiState>,
    headers: HeaderMap,
    Json(req): Json<UserTenantsReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let username = if let Some(u) = req.username {
        u
    } else if let Some(uid) = req.user_id {
        let Some(user) = st.auth.get_user_by_id(uid).await else {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
            )
                .into_response();
        };
        user.username
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "username or userId required" })),
        )
            .into_response();
    };
    let tenants = if !req.tenant_ids.is_empty() || req.tenants.is_empty() {
        st.auth.resolve_tenant_ids(&req.tenant_ids).await
    } else {
        req.tenants
    };
    match st.auth.set_user_tenants(&username, tenants).await {
        Ok(u) => Json(json!({ "message": lang.msg("SuccessUserTenantsUpdated"), "data": u })).into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

async fn delete_user(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path(username): Path<String>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    match st.auth.delete_user(&username).await {
        Ok(()) => Json(json!({ "message": lang.msg("SuccessUserDeleted") })).into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorUserNotFound") })),
        )
            .into_response(),
    }
}

async fn list_tenants(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
) -> Json<Value> {
    let lang = Lang::from_headers(&headers);
    let is_admin = claims.role == "admin";
    let list = if is_admin {
        st.auth.list_tenants().await
    } else if let Some(u) = st.auth.get_user(&claims.username).await {
        st.auth.resolve_user_tenants(&u).await
    } else {
        Vec::new()
    };
    let data: Vec<Value> = list.iter().map(|t| t.to_api_json(is_admin)).collect();
    Json(json!({ "message": lang.msg("SuccessTenantInfo"), "data": data }))
}

async fn get_tenant(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let is_admin = claims.role == "admin";
    if let Some(allowed) = allowed_tenants_for(&st, &claims).await
        && !allowed.contains(&name)
    {
        return forbidden(lang.msg("ErrorTenantPermissionError"));
    }
    match st.auth.get_tenant(&name).await {
        Some(t) => Json(json!({ "message": lang.msg("SuccessTenantInfo"), "data": t.to_api_json(is_admin) }))
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg_with("ErrorTenantNotFound", &[("Name", &name)]) })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateTenantReq {
    name: String,
    prefix: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    jwt_secret_key: Option<String>,
}

async fn create_tenant(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Json(req): Json<CreateTenantReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    if req.name.trim().is_empty() || req.prefix.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": lang.msg("ErrorTenantRequiredFields") })),
        )
            .into_response();
    }
    match st
        .auth
        .create_tenant_with_secret(req.name, req.prefix, req.description, req.jwt_secret_key)
        .await
    {
        Ok(t) => {
            reload_tenant_auth(&st).await;
            (
                StatusCode::CREATED,
                Json(json!({ "message": lang.msg("SuccessTenantCreated"), "id": t.id, "data": t.to_api_json(true) })),
            )
                .into_response()
        }
        Err(e) => {
            let (status, msg) = if e.contains("root tenant prefix") {
                (StatusCode::BAD_REQUEST, e)
            } else if e.contains("prefix") {
                (
                    StatusCode::CONFLICT,
                    lang.msg("ErrorTenantPrefixExists").to_string(),
                )
            } else if e.contains("exists") {
                (
                    StatusCode::CONFLICT,
                    lang.msg("ErrorTenantNameExists").to_string(),
                )
            } else {
                (StatusCode::BAD_REQUEST, e)
            };
            (status, Json(json!({ "error": msg }))).into_response()
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateTenantReq {
    name: String,
    prefix: Option<String>,
    description: Option<String>,
    is_active: Option<bool>,
    #[serde(default)]
    jwt_secret_key: Option<String>,
}

async fn update_tenant(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Json(req): Json<UpdateTenantReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    match st
        .auth
        .update_tenant_with_secret(
            &req.name,
            req.prefix,
            req.description,
            req.is_active,
            req.jwt_secret_key,
        )
        .await
    {
        Ok(t) => {
            reload_tenant_auth(&st).await;
            Json(json!({ "message": lang.msg("SuccessTenantUpdated"), "data": t.to_api_json(true) }))
                .into_response()
        }
        Err(e) => {
            let status = if e.contains("root tenant prefix") {
                StatusCode::BAD_REQUEST
            } else if e.contains("exists") {
                StatusCode::CONFLICT
            } else {
                StatusCode::NOT_FOUND
            };
            (status, Json(json!({ "error": e }))).into_response()
        }
    }
}

async fn delete_tenant(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    match st.auth.delete_tenant(&name).await {
        Ok(()) => {
            reload_tenant_auth(&st).await;
            Json(json!({ "message": lang.msg("SuccessTenantDeleted") })).into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListConfigsQuery {
    tenant_id: Option<String>,
    tenant: Option<String>,
    #[serde(default)]
    include_deleted: Option<bool>,
}

async fn list_configs(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Query(q): Query<ListConfigsQuery>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let tenant_name = if let Some(t) = q.tenant.filter(|s| !s.trim().is_empty()) {
        Some(t)
    } else if let Some(tid_str) = q.tenant_id.filter(|s| !s.trim().is_empty()) {
        // Match `unla/internal/apiserver/handler/mcp.go:375-385, 440-447`:
        // invalid non-numeric tenantId -> 400; nonexistent tenantId -> 404.
        let Ok(id) = tid_str.parse::<u64>() else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Invalid tenantId parameter" })),
            )
                .into_response();
        };
        if id > 0 {
            let Some(t) = st.auth.get_tenant_by_id(id).await else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": lang.msg_with("ErrorTenantNotFound", &[("Name", &tid_str)]) })),
                )
                    .into_response();
            };
            Some(t.name)
        } else {
            None
        }
    } else {
        None
    };

    let allowed = allowed_tenants_for(&st, &claims).await;
    if let (Some(want), Some(set)) = (&tenant_name, &allowed)
        && !set.contains(want)
    {
        return forbidden(lang.msg("ErrorTenantPermissionError"));
    }

    let res = if q.include_deleted.unwrap_or(false) {
        st.store.list_all_including_deleted(tenant_name.as_deref()).await
    } else {
        st.store.list(tenant_name.as_deref()).await
    };
    match res {
        Ok(mut list) => {
            if let Some(set) = allowed {
                list.retain(|c| set.contains(&c.tenant));
            }
            Json(json!({ "message": lang.msg("SuccessMCPServerList"), "data": list })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn create_config(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let mut cfg = match parse_config_body(&headers, &body) {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", &e)]) })),
            )
                .into_response();
        }
    };
    if cfg.name.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", "Server name is required in configuration")]) })),
        )
            .into_response();
    }
    if cfg.tenant.trim().is_empty() {
        cfg.tenant = "default".into();
    }
    cfg.apply_benlai_claim_headers();
    if let Err((code, msg)) = check_tenant_permission(&st, &claims, &cfg.tenant, Some(&cfg), lang).await {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    // Match `unla/internal/apiserver/handler/mcp.go:552-558`: duplicate config -> 409 Conflict.
    if matches!(st.store.get(&cfg.tenant, &cfg.name).await, Ok(Some(_))) {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": lang.msg("ErrorMCPServerExists") })),
        )
            .into_response();
    }
    if let Ok(existing) = st.store.list(None).await {
        let merged = merge_configs(&existing, &cfg);
        if let Err(e) = validate_mcp_configs(&merged) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", &e.to_string())]) })),
            )
                .into_response();
        }
    }
    let cfg_for_caps = cfg.clone();
    match st.store.create(cfg, &claims.username).await {
        Ok(()) => {
            if let Err(e) = reload_hot_state(&st, Some(&cfg_for_caps)).await {
                tracing::error!(error = %e, "failed to notify gateway after create_config");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
                )
                    .into_response();
            }
            if let Some(cap) = st.capabilities.clone() {
                cap.invalidate(&cfg_for_caps.tenant, &cfg_for_caps.name).await;
                // Match `unla/internal/apiserver/handler/mcp.go:606-611`: immediate background capabilities fetch.
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(30),
                        cap.get_or_fetch(&cfg_for_caps),
                    )
                    .await;
                });
            }
            (
                StatusCode::CREATED,
                Json(json!({ "message": lang.msg("SuccessMCPServerCreated"), "status": "success" })),
            )
                .into_response()
        }
        Err(mcp_store::error::StoreError::Conflict(_)) => (
            StatusCode::CONFLICT,
            Json(json!({ "error": lang.msg("ErrorMCPServerExists") })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn update_config(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let mut cfg = match parse_config_body(&headers, &body) {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", &e)]) })),
            )
                .into_response();
        }
    };
    if cfg.tenant.trim().is_empty() {
        cfg.tenant = "default".into();
    }
    cfg.apply_benlai_claim_headers();
    // Match `unla/internal/apiserver/handler/mcp.go:296-303`: missing server -> 404 Not Found.
    if !matches!(st.store.get(&cfg.tenant, &cfg.name).await, Ok(Some(_))) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorMCPServerNotFound") })),
        )
            .into_response();
    }
    if let Err((code, msg)) = check_tenant_permission(&st, &claims, &cfg.tenant, Some(&cfg), lang).await {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    if let Ok(existing) = st.store.list(None).await {
        let merged = merge_configs(&existing, &cfg);
        if let Err(e) = validate_mcp_configs(&merged) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", &e.to_string())]) })),
            )
                .into_response();
        }
    }
    let tenant = cfg.tenant.clone();
    let name = cfg.name.clone();
    let cfg_for_notify = cfg.clone();
    match st.store.update(cfg, &claims.username).await {
        Ok(()) => {
            if let Some(cap) = &st.capabilities {
                cap.invalidate(&tenant, &name).await;
            }
            if let Err(e) = reload_hot_state(&st, Some(&cfg_for_notify)).await {
                tracing::error!(error = %e, "failed to notify gateway after update_config");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
                )
                    .into_response();
            }
            Json(json!({ "message": lang.msg("SuccessMCPServerUpdated"), "status": "success" }))
                .into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn delete_config(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path((tenant, name)): Path<(String, String)>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let existing_cfg = match st.store.get(&tenant, &name).await {
        Ok(Some(c)) => c,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": lang.msg("ErrorMCPServerNotFound") })),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };
    if let Err((code, msg)) =
        check_tenant_permission(&st, &claims, &existing_cfg.tenant, Some(&existing_cfg), lang).await
    {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    match st.store.delete(&tenant, &name, &claims.username).await {
        Ok(()) => {
            if let Some(cap) = &st.capabilities {
                cap.invalidate(&tenant, &name).await;
            }
            let mut deleted_cfg = existing_cfg;
            deleted_cfg.deleted_at = Some(chrono::Utc::now().to_rfc3339());
            if let Err(e) = reload_hot_state(&st, Some(&deleted_cfg)).await {
                tracing::error!(error = %e, "failed to notify gateway after delete_config");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
                )
                    .into_response();
            }
            Json(json!({ "message": lang.msg("SuccessMCPServerDeleted"), "status": "success" }))
                .into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn sync_configs(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    if let Some(cap) = &st.capabilities {
        cap.invalidate_all().await;
    }
    if let Err(e) = reload_hot_state(&st, None).await {
        tracing::error!(error = %e, "failed to notify gateway during sync_configs");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
        )
            .into_response();
    }
    Json(json!({ "message": lang.msg("SuccessMCPServerSynced"), "status": "success" })).into_response()
}

async fn list_config_names(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Query(q): Query<ListConfigsQuery>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let t = if let Some(tenant) = q.tenant.filter(|s| !s.trim().is_empty()) {
        Some(tenant)
    } else if let Some(tid_str) = q.tenant_id.filter(|s| !s.trim().is_empty()) {
        if let Ok(id) = tid_str.parse::<u64>() {
            if id > 0 {
                let Some(rec) = st.auth.get_tenant_by_id(id).await else {
                    return (
                        StatusCode::NOT_FOUND,
                        Json(json!({ "error": lang.msg_with("ErrorTenantNotFound", &[("Name", &tid_str)]) })),
                    )
                        .into_response();
                };
                Some(rec.name)
            } else {
                None
            }
        } else {
            Some(tid_str)
        }
    } else {
        None
    };
    let allowed = allowed_tenants_for(&st, &claims).await;
    if let (Some(want), Some(set)) = (&t, &allowed)
        && !set.contains(want)
    {
        return forbidden(lang.msg("ErrorTenantPermissionError"));
    }
    let res = if q.include_deleted.unwrap_or(false) {
        st.store.list_all_including_deleted(t.as_deref()).await
    } else {
        st.store.list(t.as_deref()).await
    };
    match res {
        Ok(mut list) => {
            if let Some(set) = allowed {
                list.retain(|c| set.contains(&c.tenant));
            }
            let names: Vec<String> = list.into_iter().map(|c| c.name).collect();
            Json(json!({ "data": names })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

fn default_tenant() -> String {
    "default".into()
}

async fn normalize_config_yaml(
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if claims.role != "admin" {
        return forbidden(lang.msg("ErrorForbidden"));
    }
    let mut cfg = match MCPConfig::from_yaml(&body) {
        Ok(c) => c,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("invalid YAML: {e}") })),
            )
                .into_response();
        }
    };
    cfg.apply_benlai_claim_headers();
    if let Err(e) = cfg.validate() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response();
    }
    Json(json!({ "data": cfg })).into_response()
}

async fn clear_config_history(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path((tenant, name)): Path<(String, String)>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if let Err((status, msg)) = check_tenant_permission(&st, &claims, &tenant, None, lang).await {
        return (status, Json(json!({ "error": msg }))).into_response();
    }
    match st.store.clear_history(&tenant, &name).await {
        Ok(deleted) => Json(json!({ "data": { "deleted": deleted } })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn list_config_versions(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Query(params): Query<Vec<(String, String)>>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let mut tenant: Option<String> = None;
    let mut names: HashSet<String> = HashSet::new();
    for (k, v) in params {
        match k.as_str() {
            "tenant" if !v.trim().is_empty() => tenant = Some(v),
            "name" | "names" if !v.trim().is_empty() => {
                for part in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    names.insert(part.to_string());
                }
            }
            _ => {}
        }
    }

    let allowed = allowed_tenants_for(&st, &claims).await;
    if let (Some(want), Some(set)) = (&tenant, &allowed)
        && !set.contains(want)
    {
        return forbidden(lang.msg("ErrorTenantPermissionError"));
    }

    // Match `unla/internal/apiserver/handler/mcp.go:753-809`:
    // Always list all configs (including deleted), then filter by tenant, user permissions, and names.
    let targets: Vec<(String, String)> = match st.store.list_all_including_deleted(tenant.as_deref()).await {
        Ok(cfgs) => cfgs
            .into_iter()
            .filter(|c| allowed.as_ref().is_none_or(|set| set.contains(&c.tenant)))
            .filter(|c| names.is_empty() || names.contains(&c.name))
            .map(|c| (c.tenant, c.name))
            .collect(),
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e.to_string() })),
            )
                .into_response();
        }
    };

    let mut collected = Vec::new();
    for (t, n) in targets {
        match st.store.list_versions(&t, &n).await {
            Ok(list) => collected.extend(list),
            Err(e) => {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": e.to_string() })),
                )
                    .into_response();
            }
        }
    }

    // Sort descending by created_at then version (matching `unla/internal/apiserver/handler/mcp.go:828-830`)
    collected.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.version.cmp(&a.version))
    });

    // Serialize version sections as JSON strings matching `unla/internal/mcp/storage/model.go`
    // and `unla/web/src/pages/gateway/config-versions.tsx:parseJsonString`.
    let out: Vec<Value> = collected
        .into_iter()
        .map(|v| {
            let routers = serde_json::to_string(&v.content.routers).unwrap_or_else(|_| "[]".into());
            let servers = serde_json::to_string(&v.content.servers).unwrap_or_else(|_| "[]".into());
            let tools = serde_json::to_string(&v.content.tools).unwrap_or_else(|_| "[]".into());
            let prompts = serde_json::to_string(&v.content.prompts).unwrap_or_else(|_| "[]".into());
            let mcp_servers = serde_json::to_string(&v.content.mcp_servers).unwrap_or_else(|_| "[]".into());
            json!({
                "version": v.version,
                "created_by": v.created_by,
                "created_at": v.created_at,
                "action_type": v.action_type,
                "name": v.name,
                "tenant": v.tenant,
                "routers": routers,
                "servers": servers,
                "tools": tools,
                "prompts": prompts,
                "mcp_servers": mcp_servers,
                "is_active": v.is_active,
                "hash": v.hash,
            })
        })
        .collect();
    Json(json!({ "message": lang.msg("SuccessMCPConfigVersions"), "data": out })).into_response()
}

async fn activate_config_version(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path((tenant, name, version)): Path<(String, String, i32)>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if let Err((code, msg)) = check_tenant_permission(&st, &claims, &tenant, None, lang).await {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    match st
        .store
        .activate_version(&tenant, &name, version, &claims.username)
        .await
    {
        Ok(cfg) => {
            if let Some(cap) = &st.capabilities {
                cap.invalidate(&tenant, &name).await;
            }
            if let Err(e) = reload_hot_state(&st, Some(&cfg)).await {
                tracing::error!(error = %e, "failed to notify gateway after activate_config_version");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
                )
                    .into_response();
            }
            Json(json!({
                "message": lang.msg("SuccessMCPServerUpdated"),
                "status": "success",
                "data": cfg
            }))
            .into_response()
        }
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn get_capabilities(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Path((tenant, name)): Path<(String, String)>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    if let Err((code, msg)) = check_tenant_permission(&st, &claims, &tenant, None, lang).await {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    match st.store.get(&tenant, &name).await {
        Ok(Some(cfg)) => {
            if let Some(cache) = &st.capabilities {
                let caps = cache.get_or_fetch(&cfg).await;
                Json(json!({ "message": lang.msg("SuccessMCPCapabilities"), "data": caps })).into_response()
            } else {
                let now = chrono::Utc::now().to_rfc3339();
                let allowed_set: HashSet<&str> = cfg
                    .servers
                    .iter()
                    .flat_map(|s| s.allowed_tools.iter().map(String::as_str))
                    .collect();
                let tools: Vec<Value> = cfg
                    .tools
                    .iter()
                    .filter(|t| allowed_set.contains(t.name.as_str()))
                    .filter_map(|t| {
                        let mut v = serde_json::to_value(t.to_tool_schema()).ok()?;
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("enabled".into(), Value::Bool(true));
                            obj.insert("lastSynced".into(), Value::String(now.clone()));
                        }
                        Some(v)
                    })
                    .collect();
                let prompts: Vec<Value> = cfg
                    .prompts
                    .iter()
                    .filter_map(|p| {
                        let mut v = serde_json::to_value(p.to_prompt_schema()).ok()?;
                        if let Some(obj) = v.as_object_mut() {
                            obj.insert("lastSynced".into(), Value::String(now.clone()));
                        }
                        Some(v)
                    })
                    .collect();
                let instructions = cfg
                    .servers
                    .iter()
                    .find_map(|s| {
                        s.instructions
                            .as_deref()
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                            .map(ToOwned::to_owned)
                    })
                    .or_else(|| {
                        cfg.mcp_servers.iter().find_map(|m| {
                            m.instructions
                                .as_deref()
                                .map(str::trim)
                                .filter(|v| !v.is_empty())
                                .map(ToOwned::to_owned)
                        })
                    });
                Json(json!({
                    "message": lang.msg("SuccessMCPCapabilities"),
                    "data": {
                        "tools": tools,
                        "prompts": prompts,
                        "resources": [],
                        "resourceTemplates": [],
                        "lastSynced": now,
                        "serverInfo": {
                            "name": cfg.name,
                            "version": env!("CARGO_PKG_VERSION")
                        },
                        "instructions": instructions
                    }
                }))
                .into_response()
            }
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": lang.msg("ErrorMCPServerNotFound") })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProbeMCPServerReq {
    #[serde(default)]
    tenant: Option<String>,
    server: MCPServerConfig,
}

async fn probe_mcp_server(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Json(req): Json<ProbeMCPServerReq>,
) -> Response {
    let lang = Lang::from_headers(&headers);
    let tenant_name = req
        .tenant
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    if let Err((code, msg)) = check_tenant_permission(&st, &claims, tenant_name, None, lang).await {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    if let Err(e) = req.server.validate() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": lang.msg_with("ErrorMCPServerValidation", &[("Reason", &e.to_string())])
            })),
        )
            .into_response();
    }

    let probe_res = if let Some(cap) = &st.capabilities {
        cap.probe_mcp_server(&req.server).await
    } else {
        let exec = match HttpExecutor::new(InternalNetworkAcl::disabled()) {
            Ok(e) => Arc::new(e),
            Err(e) => return e.into_response(),
        };
        let fallback_cap = CapabilitiesCache::new(std::time::Duration::from_secs(1), exec, StdioPool::new());
        fallback_cap.probe_mcp_server(&req.server).await
    };

    match probe_res {
        Ok(data) => Json(json!({ "status": "success", "data": data })).into_response(),
        Err(e) => e.into_response(),
    }
}

#[derive(Deserialize)]
struct OpenApiQuery {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default = "default_tenant")]
    tenant: String,
    #[serde(default)]
    prefix: String,
}

async fn preview_openapi(headers: HeaderMap, body: Bytes) -> Response {
    let ct = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let raw_spec = if ct.contains("multipart/form-data") {
        extract_multipart_openapi(ct, &body).file_spec
    } else {
        String::from_utf8_lossy(&body).into_owned()
    };

    match extract_openapi_metadata(&raw_spec) {
        Ok(meta) => (
            StatusCode::OK,
            Json(json!({
                "status": "success",
                "data": meta
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn import_openapi(
    State(st): State<ApiState>,
    Extension(claims): Extension<JwtClaims>,
    headers: HeaderMap,
    Query(q): Query<OpenApiQuery>,
    body: Bytes,
) -> Response {
    let ct = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let is_multipart = ct.contains("multipart/form-data");
    let form = if is_multipart {
        extract_multipart_openapi(ct, &body)
    } else {
        MultipartOpenApiForm {
            file_spec: String::from_utf8_lossy(&body).into_owned(),
            ..Default::default()
        }
    };
    let lang = Lang::from_headers(&headers);
    // Match `unla/internal/apiserver/handler/openapi.go:99-104`: explicit empty tenantName in multipart form -> 400.
    if is_multipart && form.tenant.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": lang.msg("ErrorTenantRequired") })),
        )
            .into_response();
    }
    let tenant = form.tenant.filter(|s| !s.trim().is_empty()).unwrap_or(q.tenant);
    let prefix = form.prefix.filter(|s| !s.trim().is_empty()).unwrap_or(q.prefix);
    let name_opt = form.name.or(q.name);
    let description_opt = form.description.or(q.description);
    let version_opt = form.version.or(q.version);

    if name_opt.as_deref().is_some_and(|s| s.trim().is_empty()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "service name is required" })),
        )
            .into_response();
    }

    let tenant_rec = match check_tenant_permission(&st, &claims, &tenant, None, lang).await {
        Ok(t) => t,
        Err((code, msg)) => return (code, Json(json!({ "error": msg }))).into_response(),
    };

    let mut cfg = match import_openapi_spec_with_options(
        &form.file_spec,
        &OpenApiImportOptions {
            name: name_opt.as_deref(),
            description: description_opt.as_deref(),
            version: version_opt.as_deref(),
            tenant: &tenant_rec.name,
            tenant_prefix: &tenant_rec.prefix,
            prefix: &prefix,
        },
    ) {
        Ok(c) => c,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };

    // Only auto-suffix colliding names when caller did not explicitly specify a service name.
    if name_opt.is_none()
        && let Ok(Some(_)) = st.store.get(&tenant_rec.name, &cfg.name).await
    {
        let suffix = &uuid::Uuid::new_v4().simple().to_string()[..4];
        let new_name = format!("{}_{suffix}", cfg.name);
        cfg.name = new_name.clone();
        if let Some(s) = cfg.servers.first_mut() {
            s.name = new_name.clone();
        }
        if let Some(r) = cfg.routers.first_mut() {
            r.server = new_name;
            if prefix.trim().is_empty() {
                r.prefix = format!(
                    "{}/{}",
                    tenant_rec.prefix.trim_end_matches('/'),
                    url_safe_slug(&cfg.name)
                );
            }
        }
    }

    if let Err((code, msg)) = check_tenant_permission(&st, &claims, &tenant_rec.name, Some(&cfg), lang).await
    {
        return (code, Json(json!({ "error": msg }))).into_response();
    }
    if let Ok(existing) = st.store.list(None).await {
        let merged = merge_configs(&existing, &cfg);
        if let Err(e) = validate_mcp_configs(&merged) {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response();
        }
    }

    if let Err(e) = st.store.create(cfg.clone(), &claims.username).await {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": e.to_string() }))).into_response();
    }
    if let Err(e) = reload_hot_state(&st, Some(&cfg)).await {
        tracing::error!(error = %e, "failed to notify gateway after import_openapi");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Failed to notify gateway: {e}") })),
        )
            .into_response();
    }

    let yaml = serde_yaml::to_string(&cfg).unwrap_or_default();
    (
        StatusCode::CREATED,
        Json(json!({
            "message": lang.msg("SuccessOpenAPIImported"),
            "status": "success",
            "config": cfg,
            "data": cfg,
            "yaml": yaml
        })),
    )
        .into_response()
}

#[derive(Default)]
struct MultipartOpenApiForm {
    file_spec: String,
    tenant: Option<String>,
    prefix: Option<String>,
    name: Option<String>,
    description: Option<String>,
    version: Option<String>,
}

fn multipart_field_name(headers: &str) -> Option<&str> {
    for line in headers.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.starts_with("content-disposition:") {
            continue;
        }
        for seg in line.split(';').skip(1) {
            let trimmed = seg.trim();
            if let Some(rest) = trimmed.strip_prefix("name=\"")
                && let Some(end) = rest.find('"')
            {
                return Some(&rest[..end]);
            }
        }
    }
    None
}

fn extract_multipart_openapi(content_type: &str, body: &[u8]) -> MultipartOpenApiForm {
    let boundary = content_type
        .split(';')
        .find_map(|p| p.trim().strip_prefix("boundary="))
        .map(|b| b.trim_matches('"'))
        .unwrap_or("");
    if boundary.is_empty() {
        return MultipartOpenApiForm {
            file_spec: String::from_utf8_lossy(body).into_owned(),
            ..Default::default()
        };
    }
    let text = String::from_utf8_lossy(body);
    let delim = format!("--{boundary}");
    let mut form = MultipartOpenApiForm::default();

    for part in text.split(&delim) {
        let Some((hdrs, content)) = part.split_once("\r\n\r\n").or_else(|| part.split_once("\n\n")) else {
            continue;
        };
        let val = content
            .trim_end_matches("\r\n")
            .trim_end_matches('\n')
            .to_string();
        match multipart_field_name(hdrs) {
            Some("file") => form.file_spec = val,
            Some("tenantName") => form.tenant = Some(val),
            Some("prefix") => form.prefix = Some(val),
            Some("name") => form.name = Some(val),
            Some("description") => form.description = Some(val),
            Some("version") => form.version = Some(val),
            _ => {}
        }
    }
    form
}

async fn list_chat_sessions(State(st): State<ApiState>) -> Json<Value> {
    Json(json!({ "data": st.chat.list_sessions().await }))
}

async fn delete_chat_session(State(st): State<ApiState>, Path(id): Path<String>) -> Json<Value> {
    st.chat.delete_session(&id).await;
    Json(json!({ "status": "ok" }))
}

#[derive(Deserialize)]
struct TitleReq {
    title: String,
}

async fn update_chat_title(
    State(st): State<ApiState>,
    Path(id): Path<String>,
    Json(req): Json<TitleReq>,
) -> Response {
    match st.chat.set_title(&id, req.title).await {
        Some(s) => Json(json!({ "data": s })).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageQuery {
    page: Option<usize>,
    page_size: Option<usize>,
}

async fn get_chat_messages(
    State(st): State<ApiState>,
    Path(id): Path<String>,
    Query(q): Query<PageQuery>,
) -> Json<Value> {
    let mut msgs = st.chat.get_messages(&id).await;
    if let (Some(page), Some(ps)) = (q.page, q.page_size)
        && page >= 1
        && ps >= 1
    {
        let start = (page - 1) * ps;
        msgs = msgs.into_iter().skip(start).take(ps).collect();
    }
    Json(json!({ "data": msgs }))
}

#[derive(Deserialize)]
struct PostMessageReq {
    #[serde(default)]
    id: Option<String>,
    #[serde(alias = "sessionId")]
    session_id: Option<String>,
    #[serde(default = "default_sender", alias = "role")]
    sender: String,
    content: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    reasoning_content: Option<String>,
    #[serde(rename = "toolCalls", default)]
    tool_calls: Option<String>,
    #[serde(rename = "toolResult", default)]
    tool_result: Option<String>,
}

fn default_sender() -> String {
    "user".into()
}

async fn post_chat_message(State(st): State<ApiState>, Json(req): Json<PostMessageReq>) -> Json<Value> {
    let msg = st
        .chat
        .append_message_full(
            req.id,
            req.session_id,
            req.sender,
            req.content,
            req.timestamp,
            req.reasoning_content,
            req.tool_calls,
            req.tool_result,
        )
        .await;
    Json(json!({ "data": msg }))
}

async fn get_system_prompt(State(st): State<ApiState>) -> Json<Value> {
    Json(json!({ "data": { "prompt": st.chat.get_system_prompt().await } }))
}

#[derive(Deserialize)]
struct PromptReq {
    prompt: String,
}

async fn put_system_prompt(State(st): State<ApiState>, Json(req): Json<PromptReq>) -> Json<Value> {
    st.chat.set_system_prompt(req.prompt).await;
    Json(json!({ "status": "ok" }))
}

fn parse_config_body(headers: &HeaderMap, body: &[u8]) -> Result<MCPConfig, String> {
    let ct = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let raw = std::str::from_utf8(body).map_err(|e| format!("invalid utf-8: {e}"))?;
    if ct.contains("json") {
        serde_json::from_str(raw).map_err(|e| e.to_string())
    } else {
        MCPConfig::from_yaml(raw).map_err(|e| e.to_string())
    }
}

async fn reload_hot_state(st: &ApiState, changed: Option<&MCPConfig>) -> Result<(), String> {
    if let Ok(list) = st.store.list(None).await {
        st.hot_state.reload(&list);
    }
    if let Some(ntf) = &st.notifier {
        ntf.notify_update(changed).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Refresh local data-plane tenant JWT secrets snapshot and trigger a secret-free reload broadcast
/// so remote gateway instances reload their `TenantAuthState` from the shared database.
async fn reload_tenant_auth(st: &ApiState) {
    let secrets = st.auth.list_tenant_jwt_secrets().await;
    st.tenant_auth.reload(secrets);
    if let Some(ntf) = &st.notifier
        && let Err(e) = ntf.notify_update(None).await
    {
        tracing::warn!(error = %e, "failed broadcasting tenant JWT reload to remote gateways");
    }
}
