use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use mcp_config::app::DatabaseConfig;
use mcp_store::db::FlexId;
use mcp_store::migration::run_migrations_if_needed;
use sea_orm::entity::prelude::*;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectOptions, Database, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

// ============================================================================
// SeaORM Entities — 1:1 aligned with `unla/internal/apiserver/database/model.go`
// Tables: `users`, `tenants`, `user_tenants`
// ============================================================================

pub mod user_entity {
    use mcp_store::db::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "users")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub username: String,
        #[sea_orm(column_type = "Text")]
        pub password: String,
        pub role: String,
        pub is_active: bool,
        pub created_at: Option<DateTimeUtc>,
        pub updated_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod tenant_entity {
    use mcp_store::db::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "tenants")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub name: String,
        pub prefix: String,
        pub description: Option<String>,
        pub is_active: bool,
        #[sea_orm(column_type = "Text", nullable)]
        pub jwt_secret_key: Option<String>,
        pub created_at: Option<DateTimeUtc>,
        pub updated_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod user_tenant_entity {
    use mcp_store::db::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "user_tenants")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub user_id: FlexId,
        pub tenant_id: FlexId,
        pub created_at: Option<DateTimeUtc>,
        pub updated_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

// ============================================================================
// Domain DTOs & Helpers
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TenantRecord {
    pub id: u64,
    pub name: String,
    pub prefix: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
    /// Secret key used for data-plane tenant JWT verification; skipped by default serde serialization
    /// and only emitted to `admin` callers via [`TenantRecord::to_api_json`].
    #[serde(default, skip_serializing)]
    pub jwt_secret_key: String,
    #[serde(default)]
    pub has_jwt_secret: bool,
    #[serde(default = "now_rfc3339")]
    pub created_at: String,
    #[serde(default = "now_rfc3339")]
    pub updated_at: String,
}

impl TenantRecord {
    /// Serialize tenant metadata for API responses, optionally including `jwtSecretKey` for admins.
    pub fn to_api_json(&self, include_secret: bool) -> serde_json::Value {
        let mut val = serde_json::to_value(self).unwrap_or_else(|_| serde_json::json!({}));
        if include_secret && let Some(obj) = val.as_object_mut() {
            obj.insert(
                "jwtSecretKey".to_string(),
                serde_json::Value::String(self.jwt_secret_key.clone()),
            );
        }
        val
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserRecord {
    pub id: u64,
    pub username: String,
    #[serde(skip_serializing)]
    pub password: String,
    pub role: String,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default = "now_rfc3339")]
    pub created_at: String,
    #[serde(default = "now_rfc3339")]
    pub updated_at: String,
    #[serde(default, skip_serializing)]
    pub tenants: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFailure {
    InvalidCredentials,
    UserDisabled,
}

fn default_true() -> bool {
    true
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

fn hash_password(plain: &str) -> Result<String, String> {
    bcrypt::hash(plain, bcrypt::DEFAULT_COST).map_err(|e| format!("bcrypt hash failed: {e}"))
}

fn verify_password(plain: &str, stored: &str) -> bool {
    if stored.starts_with("$2") {
        bcrypt::verify(plain, stored).unwrap_or(false)
    } else {
        stored == plain
    }
}

fn tenant_model_to_rec(m: tenant_entity::Model) -> TenantRecord {
    let secret = m.jwt_secret_key.map(|s| s.trim().to_string()).unwrap_or_default();
    let has_jwt_secret = !secret.is_empty();
    TenantRecord {
        id: m.id.as_u64(),
        name: m.name,
        prefix: m.prefix,
        description: m.description.unwrap_or_default(),
        is_active: m.is_active,
        jwt_secret_key: secret,
        has_jwt_secret,
        created_at: m.created_at.map(|d| d.to_rfc3339()).unwrap_or_else(now_rfc3339),
        updated_at: m.updated_at.map(|d| d.to_rfc3339()).unwrap_or_else(now_rfc3339),
    }
}

fn user_model_to_rec(m: user_entity::Model, tenants: Vec<String>) -> UserRecord {
    UserRecord {
        id: m.id.as_u64(),
        username: m.username,
        password: m.password,
        role: m.role,
        is_active: m.is_active,
        created_at: m.created_at.map(|d| d.to_rfc3339()).unwrap_or_else(now_rfc3339),
        updated_at: m.updated_at.map(|d| d.to_rfc3339()).unwrap_or_else(now_rfc3339),
        tenants,
    }
}

// ============================================================================
// SeaORM DB Backend (`users`, `tenants`, `user_tenants`)
// ============================================================================

#[derive(Clone)]
struct AuthDb {
    db: DatabaseConnection,
}

impl AuthDb {
    async fn connect(cfg: &DatabaseConfig) -> Result<Self, String> {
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
            .map_err(|e| format!("auth db connect ({}): {e}", cfg.db_type))?;
        let this = Self { db };
        if cfg.should_auto_migrate() {
            run_migrations_if_needed(cfg, &this.db).await?;
        }
        Ok(this)
    }

    async fn tenant_names_for_user(&self, user_id: FlexId) -> Vec<String> {
        let Ok(links) = user_tenant_entity::Entity::find()
            .filter(user_tenant_entity::Column::UserId.eq(user_id))
            .all(&self.db)
            .await
        else {
            return Vec::new();
        };
        if links.is_empty() {
            return Vec::new();
        }
        let tids: Vec<FlexId> = links.into_iter().map(|l| l.tenant_id).collect();
        tenant_entity::Entity::find()
            .filter(tenant_entity::Column::Id.is_in(tids))
            .all(&self.db)
            .await
            .map(|rows| rows.into_iter().map(|t| t.name).collect())
            .unwrap_or_default()
    }

    async fn replace_user_tenants_in_txn(
        txn: &sea_orm::DatabaseTransaction,
        user_id: FlexId,
        tenant_names: &[String],
        now: DateTime<Utc>,
    ) -> Result<Vec<String>, String> {
        user_tenant_entity::Entity::delete_many()
            .filter(user_tenant_entity::Column::UserId.eq(user_id))
            .exec(txn)
            .await
            .map_err(|e| format!("clear user_tenants: {e}"))?;

        if tenant_names.is_empty() {
            return Ok(Vec::new());
        }
        let matching = tenant_entity::Entity::find()
            .filter(tenant_entity::Column::Name.is_in(tenant_names.to_vec()))
            .all(txn)
            .await
            .map_err(|e| format!("resolve tenants: {e}"))?;

        let mut attached = Vec::new();
        for t in matching {
            let am = user_tenant_entity::ActiveModel {
                user_id: Set(user_id),
                tenant_id: Set(t.id),
                created_at: Set(Some(now)),
                updated_at: Set(Some(now)),
                ..Default::default()
            };
            am.insert(txn)
                .await
                .map_err(|e| format!("insert user_tenant: {e}"))?;
            attached.push(t.name);
        }
        Ok(attached)
    }

    async fn ensure_defaults(&self, admin_user: &str, admin_pass: &str) -> Result<(), String> {
        let now = Utc::now();
        let default_tenant = match tenant_entity::Entity::find()
            .filter(tenant_entity::Column::Name.eq("default"))
            .one(&self.db)
            .await
            .map_err(|e| format!("query default tenant: {e}"))?
        {
            Some(t) => t,
            None => {
                let am = tenant_entity::ActiveModel {
                    name: Set("default".into()),
                    prefix: Set("/gateway".into()),
                    description: Set(Some("Default tenant for MCP Gateway".into())),
                    is_active: Set(true),
                    created_at: Set(Some(now)),
                    updated_at: Set(Some(now)),
                    ..Default::default()
                };
                am.insert(&self.db)
                    .await
                    .map_err(|e| format!("seed default tenant: {e}"))?
            }
        };

        if user_entity::Entity::find()
            .filter(user_entity::Column::Username.eq(admin_user))
            .one(&self.db)
            .await
            .map_err(|e| format!("query super admin: {e}"))?
            .is_none()
        {
            let hashed = hash_password(admin_pass)?;
            let am = user_entity::ActiveModel {
                username: Set(admin_user.to_string()),
                password: Set(hashed),
                role: Set("admin".into()),
                is_active: Set(true),
                created_at: Set(Some(now)),
                updated_at: Set(Some(now)),
                ..Default::default()
            };
            let inserted = am
                .insert(&self.db)
                .await
                .map_err(|e| format!("seed super admin: {e}"))?;
            let link = user_tenant_entity::ActiveModel {
                user_id: Set(inserted.id),
                tenant_id: Set(default_tenant.id),
                created_at: Set(Some(now)),
                updated_at: Set(Some(now)),
                ..Default::default()
            };
            let _ = link.insert(&self.db).await;
        }
        Ok(())
    }
}

// ============================================================================
// AuthStore (stateless direct DB via SeaORM, or in-memory fallback when no DB)
// ============================================================================

struct AuthInner {
    next_id: u64,
    users: BTreeMap<String, UserRecord>,
    tenants: BTreeMap<String, TenantRecord>,
}

#[derive(Clone)]
pub struct AuthStore {
    inner: Arc<RwLock<AuthInner>>,
    db: Option<AuthDb>,
}

impl AuthStore {
    pub fn with_admin(username: &str, password: &str) -> Self {
        let now = now_rfc3339();
        let mut inner = AuthInner {
            next_id: 2,
            users: BTreeMap::new(),
            tenants: BTreeMap::new(),
        };
        inner.tenants.insert(
            "default".into(),
            TenantRecord {
                id: 1,
                name: "default".into(),
                prefix: "/gateway".into(),
                description: "Default tenant for MCP Gateway".into(),
                is_active: true,
                jwt_secret_key: String::new(),
                has_jwt_secret: false,
                created_at: now.clone(),
                updated_at: now.clone(),
            },
        );
        let hashed = hash_password(password).unwrap_or_else(|_| password.to_string());
        inner.users.insert(
            username.into(),
            UserRecord {
                id: 1,
                username: username.into(),
                password: hashed,
                role: "admin".into(),
                is_active: true,
                created_at: now.clone(),
                updated_at: now,
                tenants: vec!["default".into()],
            },
        );
        Self {
            inner: Arc::new(RwLock::new(inner)),
            db: None,
        }
    }

    pub async fn connect(
        db_cfg: &DatabaseConfig,
        admin_user: &str,
        admin_pass: &str,
    ) -> Result<Self, String> {
        let db = AuthDb::connect(db_cfg).await?;
        db.ensure_defaults(admin_user, admin_pass).await?;
        Ok(Self {
            inner: Arc::new(RwLock::new(AuthInner {
                next_id: 1,
                users: BTreeMap::new(),
                tenants: BTreeMap::new(),
            })),
            db: Some(db),
        })
    }

    pub async fn authenticate(&self, username: &str, password: &str) -> Option<UserRecord> {
        self.authenticate_detailed(username, password).await.ok()
    }

    pub async fn authenticate_detailed(
        &self,
        username: &str,
        password: &str,
    ) -> Result<UserRecord, AuthFailure> {
        let Some(u) = self.get_user(username).await else {
            return Err(AuthFailure::InvalidCredentials);
        };
        if !u.is_active {
            return Err(AuthFailure::UserDisabled);
        }
        if verify_password(password, &u.password) {
            Ok(u)
        } else {
            Err(AuthFailure::InvalidCredentials)
        }
    }

    pub async fn get_user(&self, username: &str) -> Option<UserRecord> {
        if let Some(db) = &self.db {
            let m = user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(username))
                .one(&db.db)
                .await
                .ok()??;
            let tenants = db.tenant_names_for_user(m.id).await;
            return Some(user_model_to_rec(m, tenants));
        }
        self.inner.read().await.users.get(username).cloned()
    }

    pub async fn get_user_by_id(&self, id: u64) -> Option<UserRecord> {
        if let Some(db) = &self.db {
            let m = user_entity::Entity::find_by_id(FlexId::from(id))
                .one(&db.db)
                .await
                .ok()??;
            let tenants = db.tenant_names_for_user(m.id).await;
            return Some(user_model_to_rec(m, tenants));
        }
        self.inner
            .read()
            .await
            .users
            .values()
            .find(|u| u.id == id)
            .cloned()
    }

    pub async fn resolve_tenant_ids(&self, ids: &[u64]) -> Vec<String> {
        if ids.is_empty() {
            return Vec::new();
        }
        if let Some(db) = &self.db {
            let id_list: Vec<FlexId> = ids.iter().map(|&i| FlexId::from(i)).collect();
            return tenant_entity::Entity::find()
                .filter(tenant_entity::Column::Id.is_in(id_list))
                .all(&db.db)
                .await
                .map(|rows| rows.into_iter().map(|t| t.name).collect())
                .unwrap_or_default();
        }
        let g = self.inner.read().await;
        ids.iter()
            .filter_map(|id| g.tenants.values().find(|t| t.id == *id).map(|t| t.name.clone()))
            .collect()
    }

    pub async fn list_users(&self) -> Vec<UserRecord> {
        if let Some(db) = &self.db {
            let Ok(users) = user_entity::Entity::find()
                .order_by_desc(user_entity::Column::CreatedAt)
                .all(&db.db)
                .await
            else {
                return Vec::new();
            };
            let links = user_tenant_entity::Entity::find()
                .all(&db.db)
                .await
                .unwrap_or_default();
            let tenants_by_id: HashMap<FlexId, String> = tenant_entity::Entity::find()
                .all(&db.db)
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|t| (t.id, t.name))
                .collect();
            let mut by_user: HashMap<FlexId, Vec<String>> = HashMap::new();
            for l in links {
                if let Some(name) = tenants_by_id.get(&l.tenant_id) {
                    by_user.entry(l.user_id).or_default().push(name.clone());
                }
            }
            return users
                .into_iter()
                .map(|u| {
                    let ts = by_user.remove(&u.id).unwrap_or_default();
                    user_model_to_rec(u, ts)
                })
                .collect();
        }
        self.inner.read().await.users.values().cloned().collect()
    }

    pub async fn create_user(
        &self,
        username: String,
        password: String,
        role: String,
        tenants: Vec<String>,
    ) -> Result<UserRecord, String> {
        let hashed = hash_password(&password)?;
        let role = if role.is_empty() { "normal".into() } else { role };

        if let Some(db) = &self.db {
            let now = Utc::now();
            let txn = db.db.begin().await.map_err(|e| format!("begin txn: {e}"))?;
            if user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(&username))
                .one(&txn)
                .await
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err("user already exists".into());
            }
            let am = user_entity::ActiveModel {
                username: Set(username),
                password: Set(hashed),
                role: Set(role),
                is_active: Set(true),
                created_at: Set(Some(now)),
                updated_at: Set(Some(now)),
                ..Default::default()
            };
            let inserted = am.insert(&txn).await.map_err(|e| format!("insert user: {e}"))?;
            let attached = AuthDb::replace_user_tenants_in_txn(&txn, inserted.id, &tenants, now).await?;
            txn.commit().await.map_err(|e| format!("commit txn: {e}"))?;
            return Ok(user_model_to_rec(inserted, attached));
        }

        let mut g = self.inner.write().await;
        if g.users.contains_key(&username) {
            return Err("user already exists".into());
        }
        let now = now_rfc3339();
        g.next_id += 1;
        let rec = UserRecord {
            id: g.next_id,
            username: username.clone(),
            password: hashed,
            role,
            is_active: true,
            created_at: now.clone(),
            updated_at: now,
            tenants,
        };
        g.users.insert(username, rec.clone());
        Ok(rec)
    }

    pub async fn update_user(
        &self,
        username: &str,
        password: Option<String>,
        role: Option<String>,
        is_active: Option<bool>,
    ) -> Result<UserRecord, String> {
        let new_hash = match password {
            Some(p) if !p.is_empty() => Some(hash_password(&p)?),
            _ => None,
        };

        if let Some(db) = &self.db {
            let Some(existing) = user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(username))
                .one(&db.db)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("user not found".into());
            };
            let uid = existing.id;
            let mut am: user_entity::ActiveModel = existing.into();
            if let Some(h) = new_hash {
                am.password = Set(h);
            }
            if let Some(r) = role
                && !r.is_empty()
            {
                am.role = Set(r);
            }
            if let Some(active) = is_active {
                am.is_active = Set(active);
            }
            am.updated_at = Set(Some(Utc::now()));
            let updated = am.update(&db.db).await.map_err(|e| format!("update user: {e}"))?;
            let tenants = db.tenant_names_for_user(uid).await;
            return Ok(user_model_to_rec(updated, tenants));
        }

        let mut g = self.inner.write().await;
        let u = g.users.get_mut(username).ok_or("user not found")?;
        if let Some(h) = new_hash {
            u.password = h;
        }
        if let Some(r) = role
            && !r.is_empty()
        {
            u.role = r;
        }
        if let Some(active) = is_active {
            u.is_active = active;
        }
        u.updated_at = now_rfc3339();
        Ok(u.clone())
    }

    pub async fn set_user_tenants(&self, username: &str, tenants: Vec<String>) -> Result<UserRecord, String> {
        if let Some(db) = &self.db {
            let now = Utc::now();
            let txn = db.db.begin().await.map_err(|e| format!("begin txn: {e}"))?;
            let Some(existing) = user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(username))
                .one(&txn)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("user not found".into());
            };
            let uid = existing.id;
            let mut am: user_entity::ActiveModel = existing.into();
            am.updated_at = Set(Some(now));
            let updated = am.update(&txn).await.map_err(|e| e.to_string())?;
            let attached = AuthDb::replace_user_tenants_in_txn(&txn, uid, &tenants, now).await?;
            txn.commit().await.map_err(|e| format!("commit txn: {e}"))?;
            return Ok(user_model_to_rec(updated, attached));
        }

        let mut g = self.inner.write().await;
        let u = g.users.get_mut(username).ok_or("user not found")?;
        u.tenants = tenants;
        u.updated_at = now_rfc3339();
        Ok(u.clone())
    }

    pub async fn delete_user(&self, username: &str) -> Result<(), String> {
        if let Some(db) = &self.db {
            let txn = db.db.begin().await.map_err(|e| format!("begin txn: {e}"))?;
            let Some(existing) = user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(username))
                .one(&txn)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("user not found".into());
            };
            user_tenant_entity::Entity::delete_many()
                .filter(user_tenant_entity::Column::UserId.eq(existing.id))
                .exec(&txn)
                .await
                .map_err(|e| e.to_string())?;
            user_entity::Entity::delete_by_id(existing.id)
                .exec(&txn)
                .await
                .map_err(|e| e.to_string())?;
            txn.commit().await.map_err(|e| format!("commit txn: {e}"))?;
            return Ok(());
        }

        let mut g = self.inner.write().await;
        g.users.remove(username).ok_or("user not found")?;
        Ok(())
    }

    pub async fn list_tenants(&self) -> Vec<TenantRecord> {
        if let Some(db) = &self.db {
            return tenant_entity::Entity::find()
                .order_by_desc(tenant_entity::Column::CreatedAt)
                .all(&db.db)
                .await
                .map(|rows| rows.into_iter().map(tenant_model_to_rec).collect())
                .unwrap_or_default();
        }
        self.inner.read().await.tenants.values().cloned().collect()
    }

    pub async fn get_tenant(&self, name: &str) -> Option<TenantRecord> {
        if let Some(db) = &self.db {
            return tenant_entity::Entity::find()
                .filter(tenant_entity::Column::Name.eq(name))
                .one(&db.db)
                .await
                .ok()
                .flatten()
                .map(tenant_model_to_rec);
        }
        self.inner.read().await.tenants.get(name).cloned()
    }

    pub async fn get_tenant_by_id(&self, id: u64) -> Option<TenantRecord> {
        if let Some(db) = &self.db {
            return tenant_entity::Entity::find_by_id(FlexId::from(id))
                .one(&db.db)
                .await
                .ok()
                .flatten()
                .map(tenant_model_to_rec);
        }
        self.inner
            .read()
            .await
            .tenants
            .values()
            .find(|t| t.id == id)
            .cloned()
    }

    pub async fn resolve_user_tenants(&self, user: &UserRecord) -> Vec<TenantRecord> {
        if user.role == "admin" {
            return self.list_tenants().await;
        }
        if let Some(db) = &self.db {
            if user.tenants.is_empty() {
                return Vec::new();
            }
            return tenant_entity::Entity::find()
                .filter(tenant_entity::Column::Name.is_in(user.tenants.clone()))
                .all(&db.db)
                .await
                .map(|rows| rows.into_iter().map(tenant_model_to_rec).collect())
                .unwrap_or_default();
        }
        let g = self.inner.read().await;
        user.tenants
            .iter()
            .filter_map(|name| g.tenants.get(name).cloned())
            .collect()
    }

    pub async fn change_password(&self, username: &str, old_pw: &str, new_pw: &str) -> Result<(), String> {
        let new_hash = hash_password(new_pw)?;
        if let Some(db) = &self.db {
            let Some(existing) = user_entity::Entity::find()
                .filter(user_entity::Column::Username.eq(username))
                .one(&db.db)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("user not found".into());
            };
            if !verify_password(old_pw, &existing.password) {
                return Err("invalid old password".into());
            }
            let mut am: user_entity::ActiveModel = existing.into();
            am.password = Set(new_hash);
            am.updated_at = Set(Some(Utc::now()));
            am.update(&db.db).await.map_err(|e| e.to_string())?;
            return Ok(());
        }

        let mut g = self.inner.write().await;
        let u = g.users.get_mut(username).ok_or("user not found")?;
        if !verify_password(old_pw, &u.password) {
            return Err("invalid old password".into());
        }
        u.password = new_hash;
        u.updated_at = now_rfc3339();
        Ok(())
    }

    pub async fn create_tenant(
        &self,
        name: String,
        prefix: String,
        description: String,
    ) -> Result<TenantRecord, String> {
        self.create_tenant_with_secret(name, prefix, description, None)
            .await
    }

    pub async fn create_tenant_with_secret(
        &self,
        name: String,
        prefix: String,
        description: String,
        jwt_secret_key: Option<String>,
    ) -> Result<TenantRecord, String> {
        let norm_prefix = normalize_tenant_prefix(&prefix);
        if norm_prefix == "/" {
            return Err("root tenant prefix '/' is not allowed".into());
        }
        let clean_secret = jwt_secret_key
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(db) = &self.db {
            let all = tenant_entity::Entity::find()
                .all(&db.db)
                .await
                .map_err(|e| e.to_string())?;
            if all.iter().any(|t| t.name == name) {
                return Err("tenant already exists".into());
            }
            if all
                .iter()
                .any(|t| prefixes_conflict(&normalize_tenant_prefix(&t.prefix), &norm_prefix))
            {
                return Err("tenant prefix already exists".into());
            }
            let now = Utc::now();
            let am = tenant_entity::ActiveModel {
                name: Set(name),
                prefix: Set(norm_prefix),
                description: Set(Some(description)),
                is_active: Set(true),
                jwt_secret_key: Set(clean_secret),
                created_at: Set(Some(now)),
                updated_at: Set(Some(now)),
                ..Default::default()
            };
            let inserted = am
                .insert(&db.db)
                .await
                .map_err(|e| format!("insert tenant: {e}"))?;
            return Ok(tenant_model_to_rec(inserted));
        }

        let mut g = self.inner.write().await;
        if g.tenants.contains_key(&name) {
            return Err("tenant already exists".into());
        }
        if g.tenants
            .values()
            .any(|t| prefixes_conflict(&normalize_tenant_prefix(&t.prefix), &norm_prefix))
        {
            return Err("tenant prefix already exists".into());
        }
        let now = now_rfc3339();
        g.next_id += 1;
        let has_jwt_secret = clean_secret.is_some();
        let rec = TenantRecord {
            id: g.next_id,
            name: name.clone(),
            prefix: norm_prefix,
            description,
            is_active: true,
            jwt_secret_key: clean_secret.unwrap_or_default(),
            has_jwt_secret,
            created_at: now.clone(),
            updated_at: now,
        };
        g.tenants.insert(name, rec.clone());
        Ok(rec)
    }

    pub async fn update_tenant(
        &self,
        name: &str,
        prefix: Option<String>,
        description: Option<String>,
        is_active: Option<bool>,
    ) -> Result<TenantRecord, String> {
        self.update_tenant_with_secret(name, prefix, description, is_active, None)
            .await
    }

    pub async fn update_tenant_with_secret(
        &self,
        name: &str,
        prefix: Option<String>,
        description: Option<String>,
        is_active: Option<bool>,
        jwt_secret_key: Option<String>,
    ) -> Result<TenantRecord, String> {
        let norm_prefix = prefix.map(|p| normalize_tenant_prefix(&p));
        if norm_prefix.as_deref() == Some("/") {
            return Err("root tenant prefix '/' is not allowed".into());
        }
        // `None` = keep existing; `Some("")` = clear secret; `Some(non_empty)` = set new secret.
        let secret_update: Option<Option<String>> = jwt_secret_key.map(|s| {
            let trimmed = s.trim().to_string();
            if trimmed.is_empty() { None } else { Some(trimmed) }
        });

        if let Some(db) = &self.db {
            let all = tenant_entity::Entity::find()
                .all(&db.db)
                .await
                .map_err(|e| e.to_string())?;
            if let Some(ref np) = norm_prefix
                && all
                    .iter()
                    .any(|t| t.name != name && prefixes_conflict(&normalize_tenant_prefix(&t.prefix), np))
            {
                return Err("tenant prefix already exists".into());
            }
            let Some(existing) = all.into_iter().find(|t| t.name == name) else {
                return Err("tenant not found".into());
            };
            let mut am: tenant_entity::ActiveModel = existing.into();
            if let Some(p) = norm_prefix {
                am.prefix = Set(p);
            }
            if let Some(d) = description {
                am.description = Set(Some(d));
            }
            if let Some(a) = is_active {
                am.is_active = Set(a);
            }
            if let Some(sec_opt) = secret_update {
                am.jwt_secret_key = Set(sec_opt);
            }
            am.updated_at = Set(Some(Utc::now()));
            let updated = am
                .update(&db.db)
                .await
                .map_err(|e| format!("update tenant: {e}"))?;
            return Ok(tenant_model_to_rec(updated));
        }

        let mut g = self.inner.write().await;
        if let Some(ref np) = norm_prefix
            && g.tenants
                .values()
                .any(|t| t.name != name && prefixes_conflict(&normalize_tenant_prefix(&t.prefix), np))
        {
            return Err("tenant prefix already exists".into());
        }
        let t = g.tenants.get_mut(name).ok_or("tenant not found")?;
        if let Some(p) = norm_prefix {
            t.prefix = p;
        }
        if let Some(d) = description {
            t.description = d;
        }
        if let Some(a) = is_active {
            t.is_active = a;
        }
        if let Some(sec_opt) = secret_update {
            t.has_jwt_secret = sec_opt.is_some();
            t.jwt_secret_key = sec_opt.unwrap_or_default();
        }
        t.updated_at = now_rfc3339();
        Ok(t.clone())
    }

    /// Return `tenant_name -> jwt_secret_key` for all active tenants that have a non-empty JWT secret.
    pub async fn list_tenant_jwt_secrets(&self) -> HashMap<String, String> {
        self.list_tenants()
            .await
            .into_iter()
            .filter(|t| t.is_active && !t.jwt_secret_key.trim().is_empty())
            .map(|t| (t.name, t.jwt_secret_key))
            .collect()
    }

    pub async fn delete_tenant(&self, name: &str) -> Result<(), String> {
        if let Some(db) = &self.db {
            let txn = db.db.begin().await.map_err(|e| format!("begin txn: {e}"))?;
            let Some(existing) = tenant_entity::Entity::find()
                .filter(tenant_entity::Column::Name.eq(name))
                .one(&txn)
                .await
                .map_err(|e| e.to_string())?
            else {
                return Err("tenant not found".into());
            };
            user_tenant_entity::Entity::delete_many()
                .filter(user_tenant_entity::Column::TenantId.eq(existing.id))
                .exec(&txn)
                .await
                .map_err(|e| e.to_string())?;
            tenant_entity::Entity::delete_by_id(existing.id)
                .exec(&txn)
                .await
                .map_err(|e| e.to_string())?;
            txn.commit().await.map_err(|e| format!("commit txn: {e}"))?;
            return Ok(());
        }

        let mut g = self.inner.write().await;
        if g.tenants.remove(name).is_none() {
            return Err("tenant not found".into());
        }
        for u in g.users.values_mut() {
            u.tenants.retain(|t| t != name);
        }
        Ok(())
    }
}

impl mcp_store::tenant_auth::TenantSecretLoader for AuthStore {
    fn load_secrets(&self) -> mcp_store::store::BoxFuture<'_, Result<HashMap<String, String>, String>> {
        Box::pin(async move { Ok(self.list_tenant_jwt_secrets().await) })
    }
}

fn normalize_tenant_prefix(prefix: &str) -> String {
    let trimmed = prefix.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return "/".into();
    }
    let no_trail = trimmed.trim_end_matches('/');
    if no_trail.starts_with('/') {
        no_trail.to_string()
    } else {
        format!("/{no_trail}")
    }
}

/// Checks exact match or parent/child path containment (`/a` conflicts with `/a/b`).
fn prefixes_conflict(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let a_slash = format!("{a}/");
    let b_slash = format!("{b}/");
    b.starts_with(&a_slash) || a.starts_with(&b_slash)
}
