use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use mcp_config::mcp::MCPConfig;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use crate::error::StoreError;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MCPConfigVersion {
    pub version: i32,
    pub created_by: String,
    pub created_at: String,
    pub action_type: String,
    pub name: String,
    pub tenant: String,
    pub content: MCPConfig,
    pub is_active: bool,
    pub hash: String,
}

pub trait ConfigStore: Send + Sync {
    fn list(&self, tenant: Option<&str>) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>>;
    fn list_all_including_deleted(
        &self,
        tenant: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        self.list(tenant)
    }
    fn get(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<Option<MCPConfig>, StoreError>>;
    fn create(&self, cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>>;
    fn update(&self, cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>>;
    fn delete(&self, tenant: &str, name: &str, actor: &str) -> BoxFuture<'_, Result<(), StoreError>>;
    fn list_versions(
        &self,
        tenant: &str,
        name: &str,
    ) -> BoxFuture<'_, Result<Vec<MCPConfigVersion>, StoreError>>;
    fn activate_version(
        &self,
        tenant: &str,
        name: &str,
        version: i32,
        actor: &str,
    ) -> BoxFuture<'_, Result<MCPConfig, StoreError>>;
    /// Deletes non-active historical versions for a config, keeping the active version.
    /// Returns the number of history records removed.
    fn clear_history(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<u64, StoreError>>;
}

#[derive(Default)]
struct MemoryInner {
    active: BTreeMap<(String, String), MCPConfig>,
    versions: HashMap<(String, String), Vec<MCPConfigVersion>>,
}

/// Thread-safe in-memory config store with version history and rollback support.
#[derive(Clone, Default)]
pub struct MemoryStore {
    inner: Arc<RwLock<MemoryInner>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn seed(&self, configs: Vec<MCPConfig>) -> Result<(), StoreError> {
        for cfg in configs {
            cfg.validate()?;
            let key = (tenant_or_default(&cfg.tenant), cfg.name.clone());
            let mut guard = self.inner.write().await;
            let mut normalized = cfg;
            normalized.tenant = key.0.clone();
            let ts = normalized
                .created_at
                .clone()
                .unwrap_or_else(|| Utc::now().to_rfc3339());
            normalized.created_at = Some(ts.clone());
            if normalized.updated_at.is_none() {
                normalized.updated_at = Some(ts.clone());
            }
            guard.active.insert(key.clone(), normalized.clone());
            push_version_with_time(&mut guard.versions, key, normalized, "Create", "system", ts);
        }
        Ok(())
    }

    pub(crate) async fn load_persisted_versions(
        &self,
        key: (String, String),
        mut history: Vec<MCPConfigVersion>,
    ) {
        if !history.is_empty() {
            history.sort_by_key(|v| v.version);
            self.inner.write().await.versions.insert(key, history);
        }
    }

    pub(crate) async fn upsert_from_disk(
        &self,
        mut cfg: MCPConfig,
        fallback_ts: String,
    ) -> Result<bool, StoreError> {
        cfg.validate()?;
        let key = (tenant_or_default(&cfg.tenant), cfg.name.clone());
        cfg.tenant = key.0.clone();
        let created_ts = cfg.created_at.clone().unwrap_or_else(|| fallback_ts.clone());
        let updated_ts = cfg.updated_at.clone().unwrap_or(fallback_ts);
        cfg.created_at = Some(created_ts.clone());
        cfg.updated_at = Some(updated_ts.clone());

        let mut guard = self.inner.write().await;
        let new_hash = compute_config_hash(&cfg);
        let (had_prev, changed) = match guard.active.get(&key) {
            Some(old) => (true, compute_config_hash(old) != new_hash),
            None => (false, true),
        };

        guard.active.insert(key.clone(), cfg.clone());
        let has_versions = guard.versions.get(&key).is_some_and(|v| !v.is_empty());
        if !has_versions {
            push_version_with_time(&mut guard.versions, key, cfg, "Create", "system", created_ts);
            return Ok(true);
        }
        if changed && had_prev {
            push_version_with_time(&mut guard.versions, key, cfg, "Update", "system", updated_ts);
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) async fn retain_active_keys(&self, present: &std::collections::HashSet<(String, String)>) {
        let mut guard = self.inner.write().await;
        guard.active.retain(|k, _| present.contains(k));
    }
}

impl ConfigStore for MemoryStore {
    fn list(&self, tenant: Option<&str>) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let guard = self.inner.read().await;
            let out = guard
                .active
                .iter()
                .filter(|((t, _), _)| tenant.as_deref().is_none_or(|want| want == t))
                .map(|(_, cfg)| cfg.clone())
                .collect();
            Ok(out)
        })
    }

    fn list_all_including_deleted(
        &self,
        tenant: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let guard = self.inner.read().await;
            let mut out: Vec<MCPConfig> = guard
                .active
                .iter()
                .filter(|((t, _), _)| tenant.as_deref().is_none_or(|want| want == t))
                .map(|(_, cfg)| cfg.clone())
                .collect();
            for (key, versions) in &guard.versions {
                if tenant.as_deref().is_some_and(|want| want != key.0) {
                    continue;
                }
                if guard.active.contains_key(key) {
                    continue;
                }
                if let Some(last) = versions.iter().max_by_key(|v| v.version) {
                    let mut cfg = last.content.clone();
                    if cfg.deleted_at.is_none() {
                        cfg.deleted_at = Some(last.created_at.clone());
                    }
                    out.push(cfg);
                }
            }
            Ok(out)
        })
    }

    fn get(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<Option<MCPConfig>, StoreError>> {
        let key = (tenant_or_default(tenant), name.to_string());
        Box::pin(async move {
            let guard = self.inner.read().await;
            Ok(guard.active.get(&key).cloned())
        })
    }

    fn create(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        Box::pin(async move {
            cfg.validate()?;
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let now = Utc::now().to_rfc3339();
            let key = (cfg.tenant.clone(), cfg.name.clone());
            let mut guard = self.inner.write().await;
            if guard.active.contains_key(&key) {
                return Err(StoreError::Conflict(format!(
                    "config '{}/{}' already exists",
                    key.0, key.1
                )));
            }
            // Match `unla/internal/mcp/storage/db.go:80-156`: re-creating a soft-deleted config
            // preserves original created_at and continues the version sequence (latestVersion + 1).
            if cfg.created_at.is_none() {
                let preserved = guard
                    .versions
                    .get(&key)
                    .and_then(|v| v.iter().min_by_key(|x| x.version))
                    .and_then(|v| {
                        v.content
                            .created_at
                            .clone()
                            .or_else(|| Some(v.created_at.clone()))
                    });
                cfg.created_at = Some(preserved.unwrap_or_else(|| now.clone()));
            }
            cfg.updated_at = Some(now);
            cfg.deleted_at = None;
            guard.active.insert(key.clone(), cfg.clone());
            push_version(&mut guard.versions, key, cfg, "Create", &actor);
            Ok(())
        })
    }

    fn update(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        Box::pin(async move {
            cfg.validate()?;
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let key = (cfg.tenant.clone(), cfg.name.clone());
            let mut guard = self.inner.write().await;
            let prev = guard
                .active
                .get(&key)
                .ok_or_else(|| StoreError::NotFound(format!("config '{}/{}'", key.0, key.1)))?;
            let now = Utc::now().to_rfc3339();
            cfg.created_at = prev.created_at.clone().or_else(|| Some(now.clone()));
            cfg.updated_at = Some(now);
            cfg.deleted_at = None;
            let new_hash = compute_config_hash(&cfg);
            let same_as_latest = guard
                .versions
                .get(&key)
                .and_then(|v| v.iter().max_by_key(|x| x.version))
                .is_some_and(|latest| latest.hash == new_hash);
            guard.active.insert(key.clone(), cfg.clone());
            // Match `unla/internal/mcp/storage/db.go:258-265`: skip version creation if content hash is unchanged.
            if !same_as_latest {
                push_version(&mut guard.versions, key, cfg, "Update", &actor);
            }
            Ok(())
        })
    }

    fn delete(&self, tenant: &str, name: &str, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let key = (tenant_or_default(tenant), name.to_string());
        let actor = actor.to_string();
        Box::pin(async move {
            let mut guard = self.inner.write().await;
            let mut prev = guard
                .active
                .remove(&key)
                .ok_or_else(|| StoreError::NotFound(format!("config '{}/{}'", key.0, key.1)))?;
            prev.deleted_at = Some(Utc::now().to_rfc3339());
            push_version(&mut guard.versions, key, prev, "Delete", &actor);
            Ok(())
        })
    }

    fn list_versions(
        &self,
        tenant: &str,
        name: &str,
    ) -> BoxFuture<'_, Result<Vec<MCPConfigVersion>, StoreError>> {
        let key = (tenant_or_default(tenant), name.to_string());
        Box::pin(async move {
            let guard = self.inner.read().await;
            let mut out = guard.versions.get(&key).cloned().unwrap_or_default();
            // Match `unla/internal/mcp/storage/db.go:382`: Order("version DESC")
            out.sort_by_key(|v| std::cmp::Reverse(v.version));
            Ok(out)
        })
    }

    fn activate_version(
        &self,
        tenant: &str,
        name: &str,
        version: i32,
        actor: &str,
    ) -> BoxFuture<'_, Result<MCPConfig, StoreError>> {
        let key = (tenant_or_default(tenant), name.to_string());
        let actor = actor.to_string();
        Box::pin(async move {
            let mut guard = self.inner.write().await;
            let list = guard
                .versions
                .get(&key)
                .ok_or_else(|| StoreError::NotFound(format!("config '{}/{}'", key.0, key.1)))?;
            let mut target = list
                .iter()
                .find(|v| v.version == version)
                .map(|v| v.content.clone())
                .ok_or_else(|| StoreError::NotFound(format!("version {version}")))?;
            target.deleted_at = None;
            target.updated_at = Some(Utc::now().to_rfc3339());
            guard.active.insert(key.clone(), target.clone());
            push_version(&mut guard.versions, key, target.clone(), "Revert", &actor);
            Ok(target)
        })
    }

    fn clear_history(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<u64, StoreError>> {
        let key = (tenant_or_default(tenant), name.to_string());
        Box::pin(async move {
            let mut guard = self.inner.write().await;
            let Some(list) = guard.versions.get_mut(&key) else {
                return Ok(0);
            };
            let before = list.len();
            let has_active = list.iter().any(|v| v.is_active);
            if has_active {
                list.retain(|v| v.is_active);
            } else if let Some(max_ver) = list.iter().map(|v| v.version).max() {
                list.retain(|v| v.version == max_ver);
            }
            Ok((before - list.len()) as u64)
        })
    }
}

/// Disk-backed YAML directory store with persistent version history (`.versions/`)
/// and live disk reload detection on `list()` / `get()`.
#[derive(Clone)]
pub struct DiskStore {
    dir: PathBuf,
    mem: MemoryStore,
    file_mtimes: Arc<RwLock<HashMap<PathBuf, (SystemTime, u64)>>>,
    key_paths: Arc<RwLock<HashMap<(String, String), PathBuf>>>,
}

impl DiskStore {
    pub async fn open(dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let dir = dir.as_ref().to_path_buf();
        tokio::fs::create_dir_all(&dir).await?;
        let versions_dir = dir.join(".versions");
        tokio::fs::create_dir_all(&versions_dir).await?;

        let mem = MemoryStore::new();

        // 1. Restore persisted version histories first so created_by / created_at / deleted configs survive restart.
        if let Ok(mut vrd) = tokio::fs::read_dir(&versions_dir).await {
            while let Ok(Some(entry)) = vrd.next_entry().await {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("json")
                    && let Ok(raw) = tokio::fs::read_to_string(&path).await
                    && let Ok(history) = serde_json::from_str::<Vec<MCPConfigVersion>>(&raw)
                    && let Some(first) = history.first()
                {
                    let key = (tenant_or_default(&first.tenant), first.name.clone());
                    mem.load_persisted_versions(key, history).await;
                }
            }
        }

        let store = Self {
            dir,
            mem,
            file_mtimes: Arc::new(RwLock::new(HashMap::new())),
            key_paths: Arc::new(RwLock::new(HashMap::new())),
        };
        store.sync_from_disk_strict(true).await?;
        Ok(store)
    }

    fn file_path(&self, tenant: &str, name: &str) -> PathBuf {
        self.dir.join(format!("{tenant}__{name}.yaml"))
    }

    async fn resolve_path(&self, tenant: &str, name: &str) -> PathBuf {
        let key = (tenant_or_default(tenant), name.to_string());
        if let Some(existing) = self.key_paths.read().await.get(&key) {
            return existing.clone();
        }
        self.file_path(&key.0, &key.1)
    }

    fn versions_file_path(&self, tenant: &str, name: &str) -> PathBuf {
        self.dir.join(".versions").join(format!("{tenant}__{name}.json"))
    }

    async fn persist_versions(&self, tenant: &str, name: &str) -> Result<(), StoreError> {
        let versions = self.mem.list_versions(tenant, name).await?;
        let path = self.versions_file_path(tenant, name);
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let json =
            serde_json::to_string_pretty(&versions).map_err(|e| StoreError::Internal(e.to_string()))?;
        tokio::fs::write(path, json).await?;
        Ok(())
    }

    async fn record_file_stat(&self, path: &Path) {
        if let Ok(meta) = tokio::fs::metadata(path).await
            && let Ok(mtime) = meta.modified()
        {
            self.file_mtimes
                .write()
                .await
                .insert(path.to_path_buf(), (mtime, meta.len()));
        }
    }

    async fn sync_from_disk_strict(&self, fail_on_parse_err: bool) -> Result<(), StoreError> {
        let mut rd = tokio::fs::read_dir(&self.dir).await?;
        let mut disk_stats: HashMap<PathBuf, (SystemTime, u64)> = HashMap::new();
        while let Some(entry) = rd.next_entry().await? {
            let path = entry.path();
            if path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e == "yaml" || e == "yml")
                && let Ok(meta) = entry.metadata().await
                && meta.is_file()
            {
                let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                disk_stats.insert(path, (mtime, meta.len()));
            }
        }

        // Fast path: if no YAML file was added, removed, or modified since last scan, skip re-parsing.
        {
            let cached = self.file_mtimes.read().await;
            if !fail_on_parse_err && *cached == disk_stats {
                return Ok(());
            }
        }

        let mut present_keys = std::collections::HashSet::new();
        let mut parsed_paths: HashMap<(String, String), PathBuf> = HashMap::new();
        let mut sorted_paths: Vec<(PathBuf, SystemTime)> =
            disk_stats.iter().map(|(p, (mt, _))| (p.clone(), *mt)).collect();
        sorted_paths.sort_by(|a, b| a.0.cmp(&b.0));

        for (path, mtime) in sorted_paths {
            let raw = match tokio::fs::read_to_string(&path).await {
                Ok(r) => r,
                Err(e) if fail_on_parse_err => return Err(e.into()),
                Err(_) => continue,
            };
            let cfg = match MCPConfig::from_yaml(&raw) {
                Ok(c) => c,
                Err(e) if fail_on_parse_err => return Err(e.into()),
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "ignoring invalid yaml during disk sync");
                    continue;
                }
            };
            let tenant = tenant_or_default(&cfg.tenant);
            let name = cfg.name.clone();
            let fallback_ts = DateTime::<Utc>::from(mtime).to_rfc3339();
            let key = (tenant.clone(), name.clone());
            present_keys.insert(key.clone());
            parsed_paths.insert(key, path.clone());
            match self.mem.upsert_from_disk(cfg, fallback_ts).await {
                Ok(version_pushed) => {
                    if version_pushed {
                        let _ = self.persist_versions(&tenant, &name).await;
                    }
                }
                Err(e) if fail_on_parse_err => return Err(e),
                Err(e) => {
                    tracing::warn!(path = %path.display(), error = %e, "ignoring invalid config during disk sync");
                }
            }
        }

        self.mem.retain_active_keys(&present_keys).await;
        {
            let mut kp = self.key_paths.write().await;
            kp.retain(|k, _| present_keys.contains(k));
            for (k, p) in parsed_paths {
                kp.insert(k, p);
            }
        }
        *self.file_mtimes.write().await = disk_stats;
        Ok(())
    }
}

impl ConfigStore for DiskStore {
    fn list(&self, tenant: Option<&str>) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let _ = self.sync_from_disk_strict(false).await;
            self.mem.list(tenant.as_deref()).await
        })
    }

    fn list_all_including_deleted(
        &self,
        tenant: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let _ = self.sync_from_disk_strict(false).await;
            self.mem.list_all_including_deleted(tenant.as_deref()).await
        })
    }

    fn get(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<Option<MCPConfig>, StoreError>> {
        let tenant = tenant.to_string();
        let name = name.to_string();
        Box::pin(async move {
            let _ = self.sync_from_disk_strict(false).await;
            self.mem.get(&tenant, &name).await
        })
    }

    fn create(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        Box::pin(async move {
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let tenant = cfg.tenant.clone();
            let name = cfg.name.clone();
            self.mem.create(cfg, &actor).await?;
            let saved = self
                .mem
                .get(&tenant, &name)
                .await?
                .ok_or_else(|| StoreError::Internal("created config missing from memory".into()))?;
            let path = self.file_path(&tenant, &name);
            let yaml = serde_yaml::to_string(&saved).map_err(|e| StoreError::Internal(e.to_string()))?;
            tokio::fs::write(&path, yaml).await?;
            self.key_paths
                .write()
                .await
                .insert((tenant.clone(), name.clone()), path.clone());
            self.record_file_stat(&path).await;
            self.persist_versions(&tenant, &name).await?;
            Ok(())
        })
    }

    fn update(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        Box::pin(async move {
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let tenant = cfg.tenant.clone();
            let name = cfg.name.clone();
            let path = self.resolve_path(&tenant, &name).await;
            self.mem.update(cfg, &actor).await?;
            let saved = self
                .mem
                .get(&tenant, &name)
                .await?
                .ok_or_else(|| StoreError::Internal("updated config missing from memory".into()))?;
            let yaml = serde_yaml::to_string(&saved).map_err(|e| StoreError::Internal(e.to_string()))?;
            tokio::fs::write(&path, yaml).await?;
            self.key_paths
                .write()
                .await
                .insert((tenant.clone(), name.clone()), path.clone());
            self.record_file_stat(&path).await;
            self.persist_versions(&tenant, &name).await?;
            Ok(())
        })
    }

    fn delete(&self, tenant: &str, name: &str, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        let actor = actor.to_string();
        Box::pin(async move {
            let path = self.resolve_path(&tenant, &name).await;
            self.mem.delete(&tenant, &name, &actor).await?;
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                tokio::fs::remove_file(&path).await?;
            }
            self.key_paths
                .write()
                .await
                .remove(&(tenant.clone(), name.clone()));
            self.file_mtimes.write().await.remove(&path);
            self.persist_versions(&tenant, &name).await?;
            Ok(())
        })
    }

    fn list_versions(
        &self,
        tenant: &str,
        name: &str,
    ) -> BoxFuture<'_, Result<Vec<MCPConfigVersion>, StoreError>> {
        self.mem.list_versions(tenant, name)
    }

    fn activate_version(
        &self,
        tenant: &str,
        name: &str,
        version: i32,
        actor: &str,
    ) -> BoxFuture<'_, Result<MCPConfig, StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        let actor = actor.to_string();
        Box::pin(async move {
            let path = self.resolve_path(&tenant, &name).await;
            let cfg = self.mem.activate_version(&tenant, &name, version, &actor).await?;
            let yaml = serde_yaml::to_string(&cfg).map_err(|e| StoreError::Internal(e.to_string()))?;
            tokio::fs::write(&path, yaml).await?;
            self.key_paths
                .write()
                .await
                .insert((tenant.clone(), name.clone()), path.clone());
            self.record_file_stat(&path).await;
            self.persist_versions(&tenant, &name).await?;
            Ok(cfg)
        })
    }

    fn clear_history(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<u64, StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        Box::pin(async move {
            let removed = self.mem.clear_history(&tenant, &name).await?;
            self.persist_versions(&tenant, &name).await?;
            Ok(removed)
        })
    }
}

fn tenant_or_default(t: &str) -> String {
    if t.trim().is_empty() {
        "default".to_string()
    } else {
        t.to_string()
    }
}

/// Computes Unla-compatible SHA-256 hex digest over JSON-serialized config sections
/// (`unla/internal/mcp/storage/model.go:241-242`).
pub fn compute_config_hash(cfg: &MCPConfig) -> String {
    let routers = serde_json::to_string(&cfg.routers).unwrap_or_else(|_| "[]".into());
    let servers = serde_json::to_string(&cfg.servers).unwrap_or_else(|_| "[]".into());
    let tools = serde_json::to_string(&cfg.tools).unwrap_or_else(|_| "[]".into());
    let prompts = serde_json::to_string(&cfg.prompts).unwrap_or_else(|_| "[]".into());
    let mcp_servers = serde_json::to_string(&cfg.mcp_servers).unwrap_or_else(|_| "[]".into());
    let mut hasher = Sha256::new();
    hasher.update(routers.as_bytes());
    hasher.update(servers.as_bytes());
    hasher.update(tools.as_bytes());
    hasher.update(prompts.as_bytes());
    hasher.update(mcp_servers.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn push_version(
    versions: &mut HashMap<(String, String), Vec<MCPConfigVersion>>,
    key: (String, String),
    content: MCPConfig,
    action: &str,
    actor: &str,
) {
    push_version_with_time(versions, key, content, action, actor, Utc::now().to_rfc3339());
}

fn push_version_with_time(
    versions: &mut HashMap<(String, String), Vec<MCPConfigVersion>>,
    key: (String, String),
    content: MCPConfig,
    action: &str,
    actor: &str,
    created_at: String,
) {
    let entry = versions.entry(key.clone()).or_default();
    for v in entry.iter_mut() {
        v.is_active = false;
    }
    let next_ver = entry.iter().map(|v| v.version).max().unwrap_or(0) + 1;
    let hash = compute_config_hash(&content);
    // Match `unla/internal/mcp/storage/db.go:356-365, 413`: Delete soft-deletes ActiveVersion,
    // so after a deletion NO version has `is_active = true`.
    let is_active = action != "Delete";
    entry.push(MCPConfigVersion {
        version: next_ver,
        created_by: actor.to_string(),
        created_at,
        action_type: action.to_string(),
        name: key.1,
        tenant: key.0,
        content,
        is_active,
        hash,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disk_store_updates_and_deletes_non_canonical_yaml_without_duplication() {
        let unique = format!(
            "disk_store_non_canonical_{}_{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();

        let original_path = dir.join("rest-notes-demo.yaml");
        let canonical_path = dir.join("default__rest-notes-demo.yaml");

        let initial_yaml = r#"
name: rest-notes-demo
tenant: default
routers:
  - server: notes-svc
    prefix: /gateway/notes
servers:
  - name: notes-svc
    description: v1
    allowedTools: []
"#;
        std::fs::write(&original_path, initial_yaml).unwrap();

        let store = DiskStore::open(&dir).await.expect("open DiskStore");
        let mut cfg = store
            .get("default", "rest-notes-demo")
            .await
            .unwrap()
            .expect("initial config present");
        cfg.servers[0].description = "v2-updated".to_string();
        store.update(cfg, "admin").await.expect("update config");

        // Must overwrite original non-canonical file without creating duplicate default__rest-notes-demo.yaml.
        assert!(!canonical_path.exists());
        assert!(original_path.exists());

        // Touch file mtime/disk scan check: re-reading via list() & get() must retain v2-updated.
        let reloaded = store
            .get("default", "rest-notes-demo")
            .await
            .unwrap()
            .expect("updated config present");
        assert_eq!(reloaded.servers[0].description, "v2-updated");

        let listed = store.list(Some("default")).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].servers[0].description, "v2-updated");

        // Delete removes the tracked non-canonical file permanently.
        store
            .delete("default", "rest-notes-demo", "admin")
            .await
            .expect("delete config");
        assert!(!original_path.exists());
        assert!(store.get("default", "rest-notes-demo").await.unwrap().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
