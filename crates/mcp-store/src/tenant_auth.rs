use std::collections::HashMap;
use std::sync::Arc;

use mcp_config::app::DatabaseConfig;
use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement};
use tokio::sync::watch;

use crate::store::BoxFuture;

/// Lock-free hot-reloadable snapshot mapping active tenant names to their configured JWT secret keys.
/// Mirrors `HotState` using `tokio::sync::watch` so data-plane verification incurs zero DB IO and zero lock contention.
#[derive(Clone)]
pub struct TenantAuthState {
    tx: Arc<watch::Sender<Arc<HashMap<String, String>>>>,
    rx: watch::Receiver<Arc<HashMap<String, String>>>,
}

impl Default for TenantAuthState {
    fn default() -> Self {
        Self::new(HashMap::new())
    }
}

impl TenantAuthState {
    pub fn new(initial: HashMap<String, String>) -> Self {
        let (tx, rx) = watch::channel(Arc::new(initial));
        Self { tx: Arc::new(tx), rx }
    }

    pub fn snapshot(&self) -> Arc<HashMap<String, String>> {
        self.rx.borrow().clone()
    }

    /// Look up the configured non-empty JWT secret key for `tenant`.
    pub fn get_secret(&self, tenant: &str) -> Option<String> {
        let key = if tenant.trim().is_empty() {
            "default"
        } else {
            tenant
        };
        self.rx
            .borrow()
            .get(key)
            .filter(|s| !s.trim().is_empty())
            .cloned()
    }

    /// Atomically replace the tenant JWT secret snapshot.
    pub fn reload(&self, secrets: HashMap<String, String>) {
        if let Err(err) = self.tx.send(Arc::new(secrets)) {
            tracing::trace!(error = %err, "no active tenant-auth subscribers during reload");
        }
    }
}

/// Async loader for refreshing `TenantAuthState` across deployment modes
/// (shared SQL database for standalone `gateway` / `allinone`, or in-memory `AuthStore`).
pub trait TenantSecretLoader: Send + Sync {
    fn load_secrets(&self) -> BoxFuture<'_, Result<HashMap<String, String>, String>>;
}

/// Read-only SeaORM loader reading `(name, is_active, jwt_secret_key)` from the `tenants` table.
/// Tolerates missing `tenants` table or missing `jwt_secret_key` column (returns an empty map)
/// so standalone `gateway` nodes can boot before `apiserver` migrates the schema.
#[derive(Clone)]
pub struct DbTenantSecretLoader {
    db: DatabaseConnection,
}

impl DbTenantSecretLoader {
    pub async fn connect(cfg: &DatabaseConfig) -> Result<Self, String> {
        cfg.ensure_sqlite_parent_dir()
            .map_err(|e| format!("create sqlite parent dir: {e}"))?;
        let url = cfg.connection_url();
        let mut opt = ConnectOptions::new(url.clone());
        opt.sqlx_logging(false);
        if url.contains(":memory:") {
            opt.max_connections(1);
        }
        let db = Database::connect(opt)
            .await
            .map_err(|e| format!("tenant secret db connect ({}): {e}", cfg.db_type))?;
        Ok(Self { db })
    }
}

impl TenantSecretLoader for DbTenantSecretLoader {
    fn load_secrets(&self) -> BoxFuture<'_, Result<HashMap<String, String>, String>> {
        Box::pin(async move {
            let backend = self.db.get_database_backend();
            let stmt = Statement::from_string(
                backend,
                "SELECT name, is_active, jwt_secret_key FROM tenants".to_string(),
            );
            let rows = match self.db.query_all(stmt).await {
                Ok(r) => r,
                Err(e) => {
                    let msg = e.to_string().to_ascii_lowercase();
                    if msg.contains("no such table")
                        || msg.contains("no such column")
                        || msg.contains("doesn't exist")
                        || msg.contains("does not exist")
                        || msg.contains("unknown column")
                    {
                        return Ok(HashMap::new());
                    }
                    return Err(format!("query tenant jwt secrets: {e}"));
                }
            };
            let mut out = HashMap::new();
            for row in rows {
                let name: String = row.try_get("", "name").unwrap_or_default();
                let is_active: bool = row
                    .try_get::<bool>("", "is_active")
                    .or_else(|_| row.try_get::<i64>("", "is_active").map(|n| n != 0))
                    .or_else(|_| row.try_get::<i32>("", "is_active").map(|n| n != 0))
                    .unwrap_or(true);
                let secret: Option<String> = row.try_get("", "jwt_secret_key").ok().flatten();
                if is_active
                    && !name.trim().is_empty()
                    && let Some(sec) = secret
                {
                    let trimmed = sec.trim();
                    if !trimmed.is_empty() {
                        out.insert(name, trimmed.to_string());
                    }
                }
            }
            Ok(out)
        })
    }
}
