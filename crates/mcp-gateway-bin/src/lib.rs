pub mod mock_server;
pub mod telemetry;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use mcp_apiserver::auth_store::AuthStore;
use mcp_apiserver::capabilities::CapabilitiesCache;
use mcp_apiserver::chat_store::ChatStore;
use mcp_apiserver::jwt::JwtService;
use mcp_apiserver::router::{ApiState, RuntimeWebConfig, apiserver_router};
use mcp_config::app::{ApiServerAppConfig, GatewayAppConfig, StorageConfig, parse_duration_str};
use mcp_core::acl::InternalNetworkAcl;
use mcp_core::executor::HttpExecutor;
use mcp_core::metrics::GatewayMetrics;
use mcp_core::oauth::{OAuthStore, oauth_router_with_cors};
use mcp_core::router::{GatewayAppState, gateway_router};
use mcp_core::session::SessionStore;
use mcp_core::stdio::StdioPool;
use mcp_store::api_store::ApiStore;
use mcp_store::db::DbStore;
use mcp_store::notifier::{ReloadNotifier, build_notifier};
use mcp_store::state::{HotState, StateSnapshot};
use mcp_store::store::{ConfigStore, DiskStore, MemoryStore};
use mcp_store::tenant_auth::{DbTenantSecretLoader, TenantAuthState, TenantSecretLoader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    AllInOne,
    Gateway,
    ApiServer,
}

#[derive(Debug, Clone)]
pub struct ServerOptions {
    pub mode: RunMode,
    pub host: String,
    pub port: u16,
    pub config_dir: Option<PathBuf>,
    pub web_dir: Option<PathBuf>,
    pub admin_user: String,
    pub admin_pass: String,
    pub jwt_secret: String,
    pub issuer: String,
    pub enable_acl: bool,
    pub acl_allowlist: Vec<String>,
    pub gateway_cfg: Option<GatewayAppConfig>,
    pub apiserver_cfg: Option<ApiServerAppConfig>,
}

impl Default for ServerOptions {
    fn default() -> Self {
        Self {
            mode: RunMode::AllInOne,
            host: "0.0.0.0".into(),
            port: 5235,
            config_dir: None,
            web_dir: None,
            admin_user: "admin".into(),
            admin_pass: "admin".into(),
            jwt_secret: "change-me-in-production-32-bytes!".into(),
            issuer: "http://localhost:5235".into(),
            enable_acl: false,
            acl_allowlist: Vec::new(),
            gateway_cfg: None,
            apiserver_cfg: None,
        }
    }
}

pub async fn build_config_store(
    storage: Option<&StorageConfig>,
    config_dir: Option<&Path>,
) -> Result<Arc<dyn ConfigStore>, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(dir) = config_dir {
        return Ok(Arc::new(DiskStore::open(dir).await?));
    }
    let Some(st) = storage else {
        return Ok(Arc::new(MemoryStore::new()));
    };
    match st.storage_type.as_str() {
        "db" => Ok(Arc::new(
            DbStore::connect(&st.database, st.revision_history_limit).await?,
        )),
        "api" => Ok(Arc::new(ApiStore::new(&st.api)?)),
        "disk" if !st.disk.path.is_empty() => Ok(Arc::new(DiskStore::open(&st.disk.path).await?)),
        _ => Ok(Arc::new(MemoryStore::new())),
    }
}

pub async fn build_app(
    opts: &ServerOptions,
) -> Result<(Router, HotState), Box<dyn std::error::Error + Send + Sync>> {
    let (app, hot_state, _stdio) = build_app_with_stdio(opts).await?;
    Ok((app, hot_state))
}

pub async fn build_app_with_stdio(
    opts: &ServerOptions,
) -> Result<(Router, HotState, StdioPool), Box<dyn std::error::Error + Send + Sync>> {
    let gw_cfg = opts.gateway_cfg.clone();
    let api_cfg = opts.apiserver_cfg.clone();

    // Load runtime i18n TOML catalog if configured and present on disk
    // (matching `unla/cmd/apiserver/main.go:276-285`: empty `i18n.path` defaults to `configs/i18n`).
    if let Some(ac) = &api_cfg {
        let i18n_path = if ac.i18n.path.trim().is_empty() {
            "configs/i18n"
        } else {
            ac.i18n.path.trim()
        };
        let dir = Path::new(i18n_path);
        if dir.is_dir() {
            match mcp_apiserver::i18n::init_translations_dir(dir) {
                Ok(n) => {
                    tracing::info!(path = %dir.display(), entries = n, "loaded runtime i18n translations")
                }
                Err(e) => {
                    tracing::warn!(path = %dir.display(), error = %e, "failed loading i18n dir, using built-in catalog")
                }
            }
        }
    }

    let storage_cfg = gw_cfg
        .as_ref()
        .map(|c| &c.storage)
        .or_else(|| api_cfg.as_ref().map(|c| &c.storage))
        .filter(|s| !s.storage_type.is_empty());

    let store = build_config_store(storage_cfg, opts.config_dir.as_deref()).await?;
    let initial = store.list(None).await?;
    // Match `unla/internal/core/server.go:207, 386`: validate loaded MCP configs on startup.
    if opts.mode != RunMode::ApiServer {
        mcp_config::mcp::validate_mcp_configs(&initial)?;
    }
    let hot_state = HotState::new(StateSnapshot::build(&initial));

    // In `--mode allinone --conf configs/mcp-gateway.yaml`, `api_cfg.database` is empty while
    // `storage.database` is configured: fall back to `storage.database` so AuthStore, ChatStore,
    // and standalone Gateway tenant JWT loaders read the same DB.
    let effective_db_cfg = api_cfg
        .as_ref()
        .map(|ac| &ac.database)
        .filter(|d| !d.db_type.is_empty())
        .or_else(|| {
            gw_cfg
                .as_ref()
                .filter(|g| g.storage.storage_type == "db" && !g.storage.database.db_type.is_empty())
                .map(|g| &g.storage.database)
        });

    let auth_store = if opts.mode != RunMode::Gateway {
        if let Some(db_cfg) = effective_db_cfg {
            let admin_u = api_cfg
                .as_ref()
                .map(|ac| ac.super_admin.username.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&opts.admin_user);
            let admin_p = api_cfg
                .as_ref()
                .map(|ac| ac.super_admin.password.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&opts.admin_pass);
            AuthStore::connect(db_cfg, admin_u, admin_p)
                .await
                .map_err(|e| format!("init auth db: {e}"))?
        } else {
            AuthStore::with_admin(&opts.admin_user, &opts.admin_pass)
        }
    } else {
        AuthStore::with_admin(&opts.admin_user, &opts.admin_pass)
    };

    let tenant_secret_loader: Option<Arc<dyn TenantSecretLoader>> = if opts.mode != RunMode::Gateway {
        Some(Arc::new(auth_store.clone()))
    } else if let Some(db_cfg) = effective_db_cfg {
        Some(Arc::new(
            DbTenantSecretLoader::connect(db_cfg)
                .await
                .map_err(|e| format!("init tenant secret db loader: {e}"))?,
        ))
    } else {
        None
    };

    let initial_tenant_secrets = if let Some(loader) = &tenant_secret_loader {
        loader.load_secrets().await.unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };
    let tenant_auth = TenantAuthState::new(initial_tenant_secrets);

    let acl = if let Some(c) = &gw_cfg {
        // Match `unla/internal/core/server.go:169`: when `tool_access.internal_network.enabled`
        // is omitted in YAML (`None`), default to fail-closed `true`.
        InternalNetworkAcl {
            enabled: c.tool_access.internal_network.enabled.unwrap_or(true),
            allowlist: c.tool_access.internal_network.allowlist.clone(),
        }
    } else if opts.enable_acl {
        InternalNetworkAcl {
            enabled: true,
            allowlist: opts.acl_allowlist.clone(),
        }
    } else {
        InternalNetworkAcl::disabled()
    };

    let forward_cfg = gw_cfg.as_ref().map(|c| c.forward.clone()).unwrap_or_default();
    let trace_capture = gw_cfg
        .as_ref()
        .map(|c| c.tracing.capture.clone())
        .unwrap_or_default();
    let executor = HttpExecutor::with_options(acl, forward_cfg, trace_capture)?;
    let stdio_pool = StdioPool::new();
    stdio_pool.prestart(&initial).await;

    let sessions = if let Some(c) = &gw_cfg
        && c.session.session_type == "redis"
    {
        let ttl = parse_duration_str(&c.session.redis.ttl)
            .unwrap_or(Duration::from_secs(86_400))
            .as_secs();
        let store = SessionStore::with_redis_config(&c.session.redis, ttl)
            .map_err(|e| format!("init redis session: {e}"))?;
        store
            .ping_backend()
            .await
            .map_err(|e| format!("redis session store ping failed: {e}"))?;
        store
    } else {
        SessionStore::new()
    };

    let oauth_enabled = gw_cfg.as_ref().is_none_or(|c| c.auth.oauth2.is_some());
    let oauth = if let Some(c) = &gw_cfg
        && let Some(o2) = &c.auth.oauth2
        && o2.storage.storage_type == "redis"
    {
        let store = OAuthStore::with_redis_config(&o2.storage.redis)
            .map_err(|e| format!("init redis oauth2: {e}"))?;
        store
            .ping_backend()
            .await
            .map_err(|e| format!("redis oauth2 store ping failed: {e}"))?;
        store
    } else {
        OAuthStore::new()
    };

    let metrics = if let Some(c) = &gw_cfg {
        let buckets = (!c.metrics.buckets.is_empty()).then(|| c.metrics.buckets.clone());
        GatewayMetrics::try_new(&c.metrics.namespace, buckets)
            .map_err(|e| format!("init prometheus metrics: {e}"))?
    } else {
        GatewayMetrics::default()
    };

    let notifier: Option<Arc<dyn ReloadNotifier>> = if let Some(c) = &gw_cfg
        && !c.notifier.notifier_type.is_empty()
    {
        let ntf = build_notifier(&c.notifier)?;
        ntf.check_connection()
            .await
            .map_err(|e| format!("gateway notifier connection check failed: {e}"))?;
        Some(ntf)
    } else if let Some(c) = &api_cfg
        && !c.notifier.notifier_type.is_empty()
    {
        let ntf = build_notifier(&c.notifier)?;
        ntf.check_connection()
            .await
            .map_err(|e| format!("apiserver notifier connection check failed: {e}"))?;
        Some(ntf)
    } else {
        None
    };

    if let Some(ntf) = &notifier {
        let mut rx = ntf.subscribe();
        let store_bg = store.clone();
        let hot_bg = hot_state.clone();
        let stdio_bg = stdio_pool.clone();
        let tenant_auth_bg = tenant_auth.clone();
        let tenant_loader_bg = tenant_secret_loader.clone();
        tokio::spawn(async move {
            while rx.recv().await.is_ok() {
                if let Ok(list) = store_bg.list(None).await {
                    hot_bg.reload(&list);
                    stdio_bg.prestart(&list).await;
                    tracing::info!(configs = list.len(), "hot-reloaded gateway state via notifier");
                }
                if let Some(loader) = &tenant_loader_bg
                    && let Ok(secrets) = loader.load_secrets().await
                {
                    tenant_auth_bg.reload(secrets);
                }
            }
        });
    } else {
        // Default Unix SIGHUP listener matching Unla's default `notifier.type: signal`,
        // preventing unhandled SIGHUP termination when running `bl-mcp-gateway reload`.
        #[cfg(unix)]
        {
            let store_bg = store.clone();
            let hot_bg = hot_state.clone();
            let stdio_bg = stdio_pool.clone();
            let tenant_auth_bg = tenant_auth.clone();
            let tenant_loader_bg = tenant_secret_loader.clone();
            tokio::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                if let Ok(mut sig) = signal(SignalKind::hangup()) {
                    while sig.recv().await.is_some() {
                        if let Ok(list) = store_bg.list(None).await {
                            hot_bg.reload(&list);
                            stdio_bg.prestart(&list).await;
                            tracing::info!(configs = list.len(), "hot-reloaded gateway state via SIGHUP");
                        }
                        if let Some(loader) = &tenant_loader_bg
                            && let Ok(secrets) = loader.load_secrets().await
                        {
                            tenant_auth_bg.reload(secrets);
                        }
                    }
                }
            });
        }
    }

    if let Some(c) = &gw_cfg
        && c.reload_switch
    {
        let interval = c.normalized_reload_interval();
        let store_bg = store.clone();
        let hot_bg = hot_state.clone();
        let stdio_bg = stdio_pool.clone();
        let tenant_auth_bg = tenant_auth.clone();
        let tenant_loader_bg = tenant_secret_loader.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(interval).await;
                if let Ok(list) = store_bg.list(None).await {
                    hot_bg.reload(&list);
                    stdio_bg.prestart(&list).await;
                }
                if let Some(loader) = &tenant_loader_bg
                    && let Ok(secrets) = loader.load_secrets().await
                {
                    tenant_auth_bg.reload(secrets);
                }
            }
        });
    }

    let issuer = gw_cfg
        .as_ref()
        .and_then(|c| c.auth.oauth2.as_ref())
        .map(|o| o.issuer.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| opts.issuer.clone());

    let (metrics_enabled, metrics_path) = if let Some(c) = &gw_cfg {
        let p = if c.metrics.path.trim().is_empty() {
            "/metrics".to_string()
        } else {
            c.metrics.path.clone()
        };
        (c.metrics.enabled, p)
    } else {
        (true, "/metrics".to_string())
    };

    let gw_state = GatewayAppState {
        hot_state: hot_state.clone(),
        tenant_auth: tenant_auth.clone(),
        sessions,
        executor: Arc::new(executor.clone()),
        stdio: stdio_pool.clone(),
        oauth: oauth_enabled.then(|| oauth.clone()),
        metrics,
        metrics_enabled,
        metrics_path,
    };

    let auth_cors = gw_cfg.as_ref().and_then(|c| c.auth.cors.clone());
    let mut gw_router = gateway_router(gw_state);
    if oauth_enabled {
        gw_router = gw_router.merge(oauth_router_with_cors(oauth, issuer, auth_cors));
    }
    {
        let store_r = store.clone();
        let hot_r = hot_state.clone();
        let stdio_r = stdio_pool.clone();
        let tenant_auth_r = tenant_auth.clone();
        let tenant_loader_r = tenant_secret_loader.clone();
        gw_router = gw_router.route(
            "/_reload",
            post(move || {
                let store_r = store_r.clone();
                let hot_r = hot_r.clone();
                let stdio_r = stdio_r.clone();
                let tenant_auth_r = tenant_auth_r.clone();
                let tenant_loader_r = tenant_loader_r.clone();
                async move {
                    if let Some(loader) = &tenant_loader_r
                        && let Ok(secrets) = loader.load_secrets().await
                    {
                        tenant_auth_r.reload(secrets);
                    }
                    match store_r.list(None).await {
                        Ok(list) => {
                            hot_r.reload(&list);
                            stdio_r.prestart(&list).await;
                            (StatusCode::OK, "reloaded").into_response()
                        }
                        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                    }
                }
            }),
        );
    }

    // Spawn dedicated reload HTTP listener (`notifier.api.port` or `reload_port`) when configured
    // on a separate port from the main server, matching `unla/internal/mcp/storage/notifier/api.go`.
    if opts.mode != RunMode::ApiServer
        && let Some(c) = &gw_cfg
        && matches!(c.notifier.notifier_type.as_str(), "api" | "composite")
        && c.notifier.role != "sender"
    {
        let reload_port = if c.reload_port != 0 {
            c.reload_port
        } else {
            c.notifier.api.port
        };
        if reload_port != 0 && reload_port != opts.port {
            let store_r = store.clone();
            let hot_r = hot_state.clone();
            let stdio_r = stdio_pool.clone();
            let tenant_auth_r = tenant_auth.clone();
            let tenant_loader_r = tenant_secret_loader.clone();
            let reload_addr = format!("{}:{reload_port}", opts.host);
            let reload_app = Router::new().route(
                "/_reload",
                post(move || {
                    let store_r = store_r.clone();
                    let hot_r = hot_r.clone();
                    let stdio_r = stdio_r.clone();
                    let tenant_auth_r = tenant_auth_r.clone();
                    let tenant_loader_r = tenant_loader_r.clone();
                    async move {
                        if let Some(loader) = &tenant_loader_r
                            && let Ok(secrets) = loader.load_secrets().await
                        {
                            tenant_auth_r.reload(secrets);
                        }
                        match store_r.list(None).await {
                            Ok(list) => {
                                hot_r.reload(&list);
                                stdio_r.prestart(&list).await;
                                (
                                    StatusCode::OK,
                                    axum::Json(serde_json::json!({
                                        "status": "success",
                                        "message": "Reload triggered"
                                    })),
                                )
                                    .into_response()
                            }
                            Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
                        }
                    }
                }),
            );
            tokio::spawn(async move {
                match tokio::net::TcpListener::bind(&reload_addr).await {
                    Ok(listener) => {
                        tracing::info!(addr = %reload_addr, "api reload notifier listening");
                        if let Err(e) = axum::serve(listener, reload_app).await {
                            tracing::error!(addr = %reload_addr, error = %e, "api reload listener stopped");
                        }
                    }
                    Err(e) => {
                        tracing::error!(addr = %reload_addr, error = %e, "failed binding api reload port");
                    }
                }
            });
        }
    }

    let jwt_secret = api_cfg
        .as_ref()
        .map(|c| c.jwt.secret_key.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&opts.jwt_secret);
    let jwt_ttl = api_cfg
        .as_ref()
        .and_then(|c| parse_duration_str(&c.jwt.duration).ok())
        .filter(|d| !d.is_zero())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(86_400);

    let cap_ttl = api_cfg
        .as_ref()
        .and_then(|c| parse_duration_str(&c.mcp.capabilities_cache_ttl).ok())
        .filter(|d| !d.is_zero())
        .unwrap_or(Duration::from_secs(300));
    let cap_refresh = api_cfg
        .as_ref()
        .and_then(|c| parse_duration_str(&c.mcp.capabilities_refresh_interval).ok())
        .filter(|d| !d.is_zero())
        .unwrap_or(Duration::from_secs(120));

    let capabilities = CapabilitiesCache::new(cap_ttl, Arc::new(executor), stdio_pool.clone());
    if opts.mode != RunMode::Gateway {
        capabilities.start_background_sync(store.clone(), cap_refresh);
    }

    let runtime_cfg = if let Some(ac) = &api_cfg {
        let def = RuntimeWebConfig::default();
        RuntimeWebConfig {
            title: if ac.web.title.is_empty() {
                def.title
            } else {
                ac.web.title.clone()
            },
            logo: if ac.web.logo.is_empty() {
                def.logo
            } else {
                ac.web.logo.clone()
            },
            logo_dark: if ac.web.logo_dark.is_empty() {
                def.logo_dark
            } else {
                ac.web.logo_dark.clone()
            },
            api_base_url: if ac.web.api_base_url.is_empty() {
                def.api_base_url
            } else {
                ac.web.api_base_url.clone()
            },
            ws_base_url: if ac.web.ws_base_url.is_empty() {
                def.ws_base_url
            } else {
                ac.web.ws_base_url.clone()
            },
            mcp_gateway_base_url: ac.web.mcp_gateway_base_url.clone(),
            direct_mcp_gateway_modifier: if ac.web.direct_mcp_gateway_modifier.is_empty() {
                def.direct_mcp_gateway_modifier
            } else {
                ac.web.direct_mcp_gateway_modifier.clone()
            },
            gateway_service_base_url: if ac.web.gateway_service_base_url.is_empty() {
                def.gateway_service_base_url
            } else {
                ac.web.gateway_service_base_url.clone()
            },
            base_url: if ac.web.base_url.is_empty() {
                def.base_url
            } else {
                ac.web.base_url.clone()
            },
            debug_mode: ac.web.debug_mode,
            enable_experimental: ac.web.enable_experimental,
            llm_config_admin_only: ac.web.llm_config_admin_only,
            version: env!("CARGO_PKG_VERSION").into(),
        }
    } else {
        RuntimeWebConfig::default()
    };

    let chat_store = if let Some(db_cfg) = effective_db_cfg {
        ChatStore::connect(db_cfg)
            .await
            .map_err(|e| format!("init chat db: {e}"))?
    } else {
        ChatStore::new()
    };

    let api_state = ApiState {
        store,
        hot_state: hot_state.clone(),
        tenant_auth,
        auth: auth_store,
        jwt: JwtService::new(jwt_secret.as_bytes(), jwt_ttl),
        chat: chat_store,
        runtime_cfg,
        capabilities: Some(capabilities),
        notifier,
    };
    let api_router = apiserver_router(api_state);

    let mut app = match opts.mode {
        RunMode::AllInOne => api_router.merge(gw_router),
        RunMode::Gateway => gw_router,
        RunMode::ApiServer => api_router
            .route(
                "/healthz",
                get(|| async { axum::Json(serde_json::json!({ "status": "ok" })) }),
            )
            .route(
                "/health_check",
                get(|| async {
                    axum::Json(serde_json::json!({ "status": "ok", "message": "Health check passed." }))
                }),
            )
            .route(
                "/ready",
                get(|| async { axum::Json(serde_json::json!({ "status": "ready" })) }),
            ),
    };

    // Raise request body limit from Axum's 2 MiB default to 32 MiB to accommodate
    // large OpenAPI specifications and base64/media tool payloads safely.
    app = app.layer(DefaultBodyLimit::max(32 * 1024 * 1024));

    if let Some(web_dir) = &opts.web_dir {
        let dir = web_dir.clone();
        app = app.layer(middleware::from_fn(move |req: Request, next: Next| {
            let dir = dir.clone();
            async move { serve_spa_fallback(dir, req, next).await }
        }));
    }

    Ok((app, hot_state, stdio_pool))
}

async fn serve_spa_fallback(web_dir: PathBuf, req: Request, next: Next) -> Response {
    let is_get = req.method() == http::Method::GET;
    let is_head = req.method() == http::Method::HEAD;
    let path = req.uri().path().to_string();
    let resp = next.run(req).await;

    if (!is_get && !is_head) || resp.status() != StatusCode::NOT_FOUND || path.starts_with("/api/") {
        return resp;
    }

    let effective_path = if path == "/web" {
        "/"
    } else if let Some(stripped) = path.strip_prefix("/web/") {
        stripped
    } else {
        path.as_str()
    };
    let rel = effective_path.trim_start_matches('/');
    if !rel.is_empty() && !rel.contains("..") {
        let candidate = web_dir.join(rel);
        if let Ok(bytes) = tokio::fs::read(&candidate).await {
            return static_response(&candidate, bytes, is_head);
        }
    }

    let index = web_dir.join("index.html");
    match tokio::fs::read(&index).await {
        Ok(bytes) => static_response(&index, bytes, is_head),
        Err(_) => resp,
    }
}

fn static_response(path: &Path, bytes: Vec<u8>, head_only: bool) -> Response {
    let mime = match path.extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    };
    let len = bytes.len();
    let body = if head_only {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let mut resp = Response::new(body);
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(mime));
    if let Ok(hv) = HeaderValue::from_str(&len.to_string()) {
        resp.headers_mut().insert(header::CONTENT_LENGTH, hv);
    }
    resp
}
