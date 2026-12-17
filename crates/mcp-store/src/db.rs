use chrono::{DateTime, Utc};
use mcp_config::app::DatabaseConfig;
use mcp_config::mcp::MCPConfig;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::{ArrayType, ColumnType, Nullable, ValueType, ValueTypeErr};
use sea_orm::{
    ActiveValue::Set, ColIdx, ColumnTrait, ConnectOptions, Database, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder, QueryResult, QuerySelect, TransactionTrait, TryFromU64, TryGetError, TryGetable,
    Value as SeaValue,
};
use sha2::{Digest, Sha256};

use crate::error::StoreError;
use crate::migration::run_migrations_if_needed;
use crate::store::{BoxFuture, ConfigStore, MCPConfigVersion};

/// Cross-dialect 64-bit integer ID compatible with both signed `BIGINT` (SQLite / PostgreSQL /
/// SeaORM MySQL) and existing Go Unla `BIGINT UNSIGNED` MySQL tables (`configs/db/mysql/base.sql`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlexId(pub i64);

impl FlexId {
    pub fn as_i64(self) -> i64 {
        self.0
    }

    pub fn as_i32(self) -> i32 {
        self.0 as i32
    }

    pub fn as_u64(self) -> u64 {
        self.0 as u64
    }
}

impl From<i32> for FlexId {
    fn from(v: i32) -> Self {
        Self(i64::from(v))
    }
}

impl From<i64> for FlexId {
    fn from(v: i64) -> Self {
        Self(v)
    }
}

impl From<u64> for FlexId {
    fn from(v: u64) -> Self {
        Self(v as i64)
    }
}

impl From<FlexId> for SeaValue {
    fn from(v: FlexId) -> Self {
        SeaValue::BigInt(Some(v.0))
    }
}

impl TryGetable for FlexId {
    fn try_get_by<I: ColIdx>(res: &QueryResult, index: I) -> Result<Self, TryGetError> {
        match i64::try_get_by(res, index) {
            Ok(v) => Ok(FlexId(v)),
            Err(signed_err) => match i32::try_get_by(res, index) {
                Ok(v32) => Ok(FlexId(i64::from(v32))),
                Err(_) => match u64::try_get_by(res, index) {
                    Ok(u) => Ok(FlexId(u as i64)),
                    Err(_) => Err(signed_err),
                },
            },
        }
    }
}

impl ValueType for FlexId {
    fn try_from(v: SeaValue) -> Result<Self, ValueTypeErr> {
        match v {
            SeaValue::BigInt(Some(n)) => Ok(FlexId(n)),
            SeaValue::BigUnsigned(Some(n)) => Ok(FlexId(n as i64)),
            SeaValue::Int(Some(n)) => Ok(FlexId(i64::from(n))),
            SeaValue::Unsigned(Some(n)) => Ok(FlexId(i64::from(n))),
            _ => Err(ValueTypeErr),
        }
    }

    fn type_name() -> String {
        "FlexId".to_string()
    }

    fn array_type() -> ArrayType {
        ArrayType::BigInt
    }

    fn column_type() -> ColumnType {
        ColumnType::BigInteger
    }
}

impl Nullable for FlexId {
    fn null() -> SeaValue {
        SeaValue::BigInt(None)
    }
}

impl TryFromU64 for FlexId {
    fn try_from_u64(n: u64) -> Result<Self, DbErr> {
        Ok(FlexId(n as i64))
    }
}

// ============================================================================
// SeaORM Entities — 1:1 aligned with `unla/internal/mcp/storage/model.go`
// ============================================================================

pub mod mcp_config_entity {
    use super::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mcp_configs")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub name: String,
        pub tenant: String,
        pub created_at: Option<DateTimeUtc>,
        pub updated_at: Option<DateTimeUtc>,
        #[sea_orm(column_type = "Text", nullable)]
        pub routers: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub servers: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub tools: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub prompts: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub mcp_servers: Option<String>,
        pub deleted_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod mcp_config_version_entity {
    use super::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mcp_config_versions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub name: String,
        pub tenant: String,
        pub version: FlexId,
        pub action_type: String,
        pub created_by: Option<String>,
        pub created_at: Option<DateTimeUtc>,
        #[sea_orm(column_type = "Text", nullable)]
        pub routers: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub servers: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub tools: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub prompts: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub mcp_servers: Option<String>,
        pub hash: String,
        pub deleted_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod active_version_entity {
    use super::FlexId;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "active_versions")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: FlexId,
        pub tenant: String,
        pub name: String,
        pub version: FlexId,
        pub updated_at: DateTimeUtc,
        pub deleted_at: Option<DateTimeUtc>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

// ============================================================================
// SeaORM-backed DbStore (SQLite / PostgreSQL / MySQL)
// ============================================================================

/// SQL-backed `ConfigStore` powered by SeaORM supporting SQLite, PostgreSQL, and MySQL
/// with 1:1 Unla GORM table & column compatibility (`mcp_configs`, `mcp_config_versions`, `active_versions`).
#[derive(Clone)]
pub struct DbStore {
    db: DatabaseConnection,
    revision_history_limit: usize,
}

impl DbStore {
    pub async fn connect(cfg: &DatabaseConfig, revision_history_limit: usize) -> Result<Self, StoreError> {
        cfg.ensure_sqlite_parent_dir()
            .map_err(|e| StoreError::Internal(format!("create sqlite parent dir: {e}")))?;
        let url = cfg.connection_url();
        let mut opt = ConnectOptions::new(url.clone());
        opt.sqlx_logging(false);
        if url.contains(":memory:") {
            opt.max_connections(1);
        }
        let db = Database::connect(opt)
            .await
            .map_err(|e| StoreError::Internal(format!("db connect ({}): {e}", cfg.db_type)))?;
        let store = Self {
            db,
            revision_history_limit: if revision_history_limit == 0 {
                10
            } else {
                revision_history_limit
            },
        };
        if cfg.should_auto_migrate() {
            run_migrations_if_needed(cfg, &store.db)
                .await
                .map_err(StoreError::Internal)?;
        }
        Ok(store)
    }
}

struct SerializedParts {
    routers: String,
    servers: String,
    tools: String,
    prompts: String,
    mcp_servers: String,
    hash: String,
}

fn serialize_parts(cfg: &MCPConfig) -> Result<SerializedParts, StoreError> {
    let routers = serde_json::to_string(&cfg.routers).map_err(|e| StoreError::Internal(e.to_string()))?;
    let servers = serde_json::to_string(&cfg.servers).map_err(|e| StoreError::Internal(e.to_string()))?;
    let tools = serde_json::to_string(&cfg.tools).map_err(|e| StoreError::Internal(e.to_string()))?;
    let prompts = serde_json::to_string(&cfg.prompts).map_err(|e| StoreError::Internal(e.to_string()))?;
    let mcp_servers =
        serde_json::to_string(&cfg.mcp_servers).map_err(|e| StoreError::Internal(e.to_string()))?;
    // Exact Unla hash formula (`unla/internal/mcp/storage/model.go:240`).
    let mut hasher = Sha256::new();
    hasher.update(format!("{routers}{servers}{tools}{prompts}{mcp_servers}").as_bytes());
    let hash = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(SerializedParts {
        routers,
        servers,
        tools,
        prompts,
        mcp_servers,
        hash,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "maps denormalized config version columns without extra allocations"
)]
fn parse_parts_into_cfg(
    tenant: String,
    name: String,
    created_at: Option<DateTime<Utc>>,
    updated_at: Option<DateTime<Utc>>,
    deleted_at: Option<DateTime<Utc>>,
    routers: Option<&str>,
    servers: Option<&str>,
    tools: Option<&str>,
    prompts: Option<&str>,
    mcp_servers: Option<&str>,
) -> Result<MCPConfig, StoreError> {
    let parse_vec = |raw: Option<&str>| -> Result<serde_json::Value, StoreError> {
        let raw = raw.unwrap_or("[]");
        if raw.trim().is_empty() || raw.trim() == "null" {
            Ok(serde_json::Value::Array(Vec::new()))
        } else {
            serde_json::from_str(raw).map_err(|e| StoreError::Internal(format!("decode mcp json: {e}")))
        }
    };
    Ok(MCPConfig {
        name,
        tenant,
        created_at: created_at.map(|d| d.to_rfc3339()),
        updated_at: updated_at.map(|d| d.to_rfc3339()),
        deleted_at: deleted_at.map(|d| d.to_rfc3339()),
        routers: serde_json::from_value(parse_vec(routers)?).unwrap_or_default(),
        servers: serde_json::from_value(parse_vec(servers)?).unwrap_or_default(),
        tools: serde_json::from_value(parse_vec(tools)?).unwrap_or_default(),
        prompts: serde_json::from_value(parse_vec(prompts)?).unwrap_or_default(),
        mcp_servers: serde_json::from_value(parse_vec(mcp_servers)?).unwrap_or_default(),
    })
}

fn model_to_cfg(m: mcp_config_entity::Model) -> Result<MCPConfig, StoreError> {
    parse_parts_into_cfg(
        m.tenant,
        m.name,
        m.created_at,
        m.updated_at,
        m.deleted_at,
        m.routers.as_deref(),
        m.servers.as_deref(),
        m.tools.as_deref(),
        m.prompts.as_deref(),
        m.mcp_servers.as_deref(),
    )
}

fn version_model_to_cfg(m: &mcp_config_version_entity::Model) -> Result<MCPConfig, StoreError> {
    parse_parts_into_cfg(
        m.tenant.clone(),
        m.name.clone(),
        m.created_at,
        m.created_at,
        None,
        m.routers.as_deref(),
        m.servers.as_deref(),
        m.tools.as_deref(),
        m.prompts.as_deref(),
        m.mcp_servers.as_deref(),
    )
}

fn tenant_or_default(tenant: &str) -> String {
    if tenant.trim().is_empty() {
        "default".to_string()
    } else {
        tenant.to_string()
    }
}

async fn latest_version_in_txn(
    txn: &sea_orm::DatabaseTransaction,
    tenant: &str,
    name: &str,
) -> Result<Option<mcp_config_version_entity::Model>, StoreError> {
    mcp_config_version_entity::Entity::find()
        .filter(mcp_config_version_entity::Column::Tenant.eq(tenant))
        .filter(mcp_config_version_entity::Column::Name.eq(name))
        .order_by_desc(mcp_config_version_entity::Column::Version)
        .one(txn)
        .await
        .map_err(|e| StoreError::Internal(format!("query latest version: {e}")))
}

async fn upsert_active_version_in_txn(
    txn: &sea_orm::DatabaseTransaction,
    tenant: &str,
    name: &str,
    version: i32,
    now: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
) -> Result<(), StoreError> {
    if let Some(existing) = active_version_entity::Entity::find()
        .filter(active_version_entity::Column::Tenant.eq(tenant))
        .filter(active_version_entity::Column::Name.eq(name))
        .one(txn)
        .await
        .map_err(|e| StoreError::Internal(format!("query active_versions: {e}")))?
    {
        let mut am: active_version_entity::ActiveModel = existing.into();
        am.version = Set(FlexId::from(version));
        am.updated_at = Set(now);
        am.deleted_at = Set(deleted_at);
        am.update(txn)
            .await
            .map_err(|e| StoreError::Internal(format!("update active_versions: {e}")))?;
    } else {
        let am = active_version_entity::ActiveModel {
            tenant: Set(tenant.to_string()),
            name: Set(name.to_string()),
            version: Set(FlexId::from(version)),
            updated_at: Set(now),
            deleted_at: Set(deleted_at),
            ..Default::default()
        };
        am.insert(txn)
            .await
            .map_err(|e| StoreError::Internal(format!("insert active_versions: {e}")))?;
    }
    Ok(())
}

impl ConfigStore for DbStore {
    fn list(&self, tenant: Option<&str>) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let mut q =
                mcp_config_entity::Entity::find().filter(mcp_config_entity::Column::DeletedAt.is_null());
            if let Some(t) = tenant {
                q = q.filter(mcp_config_entity::Column::Tenant.eq(t));
            }
            let rows = q
                .order_by_asc(mcp_config_entity::Column::Tenant)
                .order_by_asc(mcp_config_entity::Column::Name)
                .all(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("list mcp_configs: {e}")))?;
            rows.into_iter().map(model_to_cfg).collect()
        })
    }

    fn list_all_including_deleted(
        &self,
        tenant: Option<&str>,
    ) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let mut q = mcp_config_entity::Entity::find();
            if let Some(t) = tenant {
                q = q.filter(mcp_config_entity::Column::Tenant.eq(t));
            }
            let rows = q
                .order_by_asc(mcp_config_entity::Column::Tenant)
                .order_by_asc(mcp_config_entity::Column::Name)
                .all(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("list all mcp_configs: {e}")))?;
            rows.into_iter().map(model_to_cfg).collect()
        })
    }

    fn get(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<Option<MCPConfig>, StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        Box::pin(async move {
            let row = mcp_config_entity::Entity::find()
                .filter(mcp_config_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_entity::Column::Name.eq(&name))
                .filter(mcp_config_entity::Column::DeletedAt.is_null())
                .one(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("get mcp_config: {e}")))?;
            row.map(model_to_cfg).transpose()
        })
    }

    fn create(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        Box::pin(async move {
            cfg.validate()?;
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let parts = serialize_parts(&cfg)?;
            let now = Utc::now();

            let txn = self
                .db
                .begin()
                .await
                .map_err(|e| StoreError::Internal(format!("begin txn: {e}")))?;

            let existing = mcp_config_entity::Entity::find()
                .filter(mcp_config_entity::Column::Tenant.eq(&cfg.tenant))
                .filter(mcp_config_entity::Column::Name.eq(&cfg.name))
                .one(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("check existing mcp_config: {e}")))?;

            let next_ver = match existing {
                Some(row) if row.deleted_at.is_none() => {
                    return Err(StoreError::Conflict(format!(
                        "config '{}/{}'",
                        cfg.tenant, cfg.name
                    )));
                }
                Some(row) => {
                    // Restore soft-deleted record preserving `created_at` (matching `unla/internal/mcp/storage/db.go:83-108`).
                    let mut am: mcp_config_entity::ActiveModel = row.into();
                    am.deleted_at = Set(None);
                    am.updated_at = Set(Some(now));
                    am.routers = Set(Some(parts.routers.clone()));
                    am.servers = Set(Some(parts.servers.clone()));
                    am.tools = Set(Some(parts.tools.clone()));
                    am.prompts = Set(Some(parts.prompts.clone()));
                    am.mcp_servers = Set(Some(parts.mcp_servers.clone()));
                    am.update(&txn)
                        .await
                        .map_err(|e| StoreError::Internal(format!("restore mcp_config: {e}")))?;
                    let latest = latest_version_in_txn(&txn, &cfg.tenant, &cfg.name).await?;
                    latest.map(|v| v.version.as_i32()).unwrap_or(0) + 1
                }
                None => {
                    let am = mcp_config_entity::ActiveModel {
                        name: Set(cfg.name.clone()),
                        tenant: Set(cfg.tenant.clone()),
                        created_at: Set(Some(now)),
                        updated_at: Set(Some(now)),
                        routers: Set(Some(parts.routers.clone())),
                        servers: Set(Some(parts.servers.clone())),
                        tools: Set(Some(parts.tools.clone())),
                        prompts: Set(Some(parts.prompts.clone())),
                        mcp_servers: Set(Some(parts.mcp_servers.clone())),
                        deleted_at: Set(None),
                        ..Default::default()
                    };
                    am.insert(&txn)
                        .await
                        .map_err(|e| StoreError::Internal(format!("insert mcp_config: {e}")))?;
                    let latest = latest_version_in_txn(&txn, &cfg.tenant, &cfg.name).await?;
                    latest.map(|v| v.version.as_i32()).unwrap_or(0) + 1
                }
            };

            let ver_am = mcp_config_version_entity::ActiveModel {
                name: Set(cfg.name.clone()),
                tenant: Set(cfg.tenant.clone()),
                version: Set(FlexId::from(next_ver)),
                action_type: Set("Create".into()),
                created_by: Set(Some(actor)),
                created_at: Set(Some(now)),
                routers: Set(Some(parts.routers)),
                servers: Set(Some(parts.servers)),
                tools: Set(Some(parts.tools)),
                prompts: Set(Some(parts.prompts)),
                mcp_servers: Set(Some(parts.mcp_servers)),
                hash: Set(parts.hash),
                deleted_at: Set(None),
                ..Default::default()
            };
            ver_am
                .insert(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("insert mcp_config_version: {e}")))?;

            upsert_active_version_in_txn(&txn, &cfg.tenant, &cfg.name, next_ver, now, None).await?;

            txn.commit()
                .await
                .map_err(|e| StoreError::Internal(format!("commit txn: {e}")))?;
            Ok(())
        })
    }

    fn update(&self, mut cfg: MCPConfig, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let actor = actor.to_string();
        let limit = self.revision_history_limit;
        Box::pin(async move {
            cfg.validate()?;
            cfg.tenant = tenant_or_default(&cfg.tenant);
            let parts = serialize_parts(&cfg)?;
            let now = Utc::now();

            let txn = self
                .db
                .begin()
                .await
                .map_err(|e| StoreError::Internal(format!("begin txn: {e}")))?;

            let Some(existing) = mcp_config_entity::Entity::find()
                .filter(mcp_config_entity::Column::Tenant.eq(&cfg.tenant))
                .filter(mcp_config_entity::Column::Name.eq(&cfg.name))
                .filter(mcp_config_entity::Column::DeletedAt.is_null())
                .one(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("query mcp_config: {e}")))?
            else {
                return Err(StoreError::NotFound(format!(
                    "config '{}/{}'",
                    cfg.tenant, cfg.name
                )));
            };

            let mut am: mcp_config_entity::ActiveModel = existing.into();
            am.updated_at = Set(Some(now));
            am.routers = Set(Some(parts.routers.clone()));
            am.servers = Set(Some(parts.servers.clone()));
            am.tools = Set(Some(parts.tools.clone()));
            am.prompts = Set(Some(parts.prompts.clone()));
            am.mcp_servers = Set(Some(parts.mcp_servers.clone()));
            am.update(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("update mcp_config: {e}")))?;

            let latest = latest_version_in_txn(&txn, &cfg.tenant, &cfg.name).await?;
            // Match `unla/internal/mcp/storage/db.go:258-265`: skip version creation if content hash unchanged.
            if let Some(ref lv) = latest
                && lv.hash == parts.hash
            {
                txn.commit()
                    .await
                    .map_err(|e| StoreError::Internal(format!("commit txn: {e}")))?;
                return Ok(());
            }

            let next_ver = latest.map(|v| v.version.as_i32()).unwrap_or(0) + 1;
            let ver_am = mcp_config_version_entity::ActiveModel {
                name: Set(cfg.name.clone()),
                tenant: Set(cfg.tenant.clone()),
                version: Set(FlexId::from(next_ver)),
                action_type: Set("Update".into()),
                created_by: Set(Some(actor)),
                created_at: Set(Some(now)),
                routers: Set(Some(parts.routers)),
                servers: Set(Some(parts.servers)),
                tools: Set(Some(parts.tools)),
                prompts: Set(Some(parts.prompts)),
                mcp_servers: Set(Some(parts.mcp_servers)),
                hash: Set(parts.hash),
                deleted_at: Set(None),
                ..Default::default()
            };
            ver_am
                .insert(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("insert mcp_config_version: {e}")))?;

            upsert_active_version_in_txn(&txn, &cfg.tenant, &cfg.name, next_ver, now, None).await?;

            // Enforce `revision_history_limit` (matching `unla/internal/mcp/storage/db.go:288-303`).
            if limit > 0 {
                let to_trim = mcp_config_version_entity::Entity::find()
                    .filter(mcp_config_version_entity::Column::Tenant.eq(&cfg.tenant))
                    .filter(mcp_config_version_entity::Column::Name.eq(&cfg.name))
                    .filter(mcp_config_version_entity::Column::DeletedAt.is_null())
                    .order_by_desc(mcp_config_version_entity::Column::Version)
                    .offset(limit as u64)
                    .limit(1000)
                    .all(&txn)
                    .await
                    .map_err(|e| StoreError::Internal(format!("query trim versions: {e}")))?;
                for row in to_trim {
                    let mut vam: mcp_config_version_entity::ActiveModel = row.into();
                    vam.deleted_at = Set(Some(now));
                    vam.update(&txn)
                        .await
                        .map_err(|e| StoreError::Internal(format!("trim version: {e}")))?;
                }
            }

            txn.commit()
                .await
                .map_err(|e| StoreError::Internal(format!("commit txn: {e}")))?;
            Ok(())
        })
    }

    fn delete(&self, tenant: &str, name: &str, actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        let actor = actor.to_string();
        Box::pin(async move {
            let now = Utc::now();
            let txn = self
                .db
                .begin()
                .await
                .map_err(|e| StoreError::Internal(format!("begin txn: {e}")))?;

            let Some(existing) = mcp_config_entity::Entity::find()
                .filter(mcp_config_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_entity::Column::Name.eq(&name))
                .filter(mcp_config_entity::Column::DeletedAt.is_null())
                .one(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("query mcp_config for delete: {e}")))?
            else {
                return Err(StoreError::NotFound(format!("config '{tenant}/{name}'")));
            };

            let cfg = model_to_cfg(existing.clone())?;
            let parts = serialize_parts(&cfg)?;
            let next_ver = latest_version_in_txn(&txn, &tenant, &name)
                .await?
                .map(|v| v.version.as_i32())
                .unwrap_or(0)
                + 1;

            let ver_am = mcp_config_version_entity::ActiveModel {
                name: Set(name.clone()),
                tenant: Set(tenant.clone()),
                version: Set(FlexId::from(next_ver)),
                action_type: Set("Delete".into()),
                created_by: Set(Some(actor)),
                created_at: Set(Some(now)),
                routers: Set(Some(parts.routers)),
                servers: Set(Some(parts.servers)),
                tools: Set(Some(parts.tools)),
                prompts: Set(Some(parts.prompts)),
                mcp_servers: Set(Some(parts.mcp_servers)),
                hash: Set(parts.hash),
                deleted_at: Set(None),
                ..Default::default()
            };
            ver_am
                .insert(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("insert delete version: {e}")))?;

            // Match `unla/internal/mcp/storage/db.go:341-364`: update + soft-delete `active_versions`
            // and soft-delete `mcp_configs`.
            upsert_active_version_in_txn(&txn, &tenant, &name, next_ver, now, Some(now)).await?;

            let mut am: mcp_config_entity::ActiveModel = existing.into();
            am.deleted_at = Set(Some(now));
            am.updated_at = Set(Some(now));
            am.update(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("soft-delete mcp_config: {e}")))?;

            txn.commit()
                .await
                .map_err(|e| StoreError::Internal(format!("commit txn: {e}")))?;
            Ok(())
        })
    }

    fn list_versions(
        &self,
        tenant: &str,
        name: &str,
    ) -> BoxFuture<'_, Result<Vec<MCPConfigVersion>, StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        Box::pin(async move {
            let rows = mcp_config_version_entity::Entity::find()
                .filter(mcp_config_version_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_version_entity::Column::Name.eq(&name))
                .filter(mcp_config_version_entity::Column::DeletedAt.is_null())
                .order_by_desc(mcp_config_version_entity::Column::Version)
                .all(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("list versions: {e}")))?;

            let active_ver = active_version_entity::Entity::find()
                .filter(active_version_entity::Column::Tenant.eq(&tenant))
                .filter(active_version_entity::Column::Name.eq(&name))
                .filter(active_version_entity::Column::DeletedAt.is_null())
                .one(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("query active_version: {e}")))?
                .map(|av| av.version);

            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let content = version_model_to_cfg(&row)?;
                let is_active = active_ver.is_some_and(|v| v == row.version);
                out.push(MCPConfigVersion {
                    version: row.version.as_i32(),
                    created_by: row.created_by.unwrap_or_default(),
                    created_at: row.created_at.map(|d| d.to_rfc3339()).unwrap_or_default(),
                    action_type: row.action_type,
                    name: row.name,
                    tenant: row.tenant,
                    content,
                    is_active,
                    hash: row.hash,
                });
            }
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
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        let actor = actor.to_string();
        Box::pin(async move {
            let now = Utc::now();
            let txn = self
                .db
                .begin()
                .await
                .map_err(|e| StoreError::Internal(format!("begin txn: {e}")))?;

            let Some(target) = mcp_config_version_entity::Entity::find()
                .filter(mcp_config_version_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_version_entity::Column::Name.eq(&name))
                .filter(mcp_config_version_entity::Column::Version.eq(FlexId::from(version)))
                .one(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("query target version: {e}")))?
            else {
                return Err(StoreError::NotFound(format!("version {version}")));
            };

            let next_ver = latest_version_in_txn(&txn, &tenant, &name)
                .await?
                .map(|v| v.version.as_i32())
                .unwrap_or(0)
                + 1;

            let revert_am = mcp_config_version_entity::ActiveModel {
                name: Set(name.clone()),
                tenant: Set(tenant.clone()),
                version: Set(FlexId::from(next_ver)),
                action_type: Set("Revert".into()),
                created_by: Set(Some(actor)),
                created_at: Set(Some(now)),
                routers: Set(target.routers.clone()),
                servers: Set(target.servers.clone()),
                tools: Set(target.tools.clone()),
                prompts: Set(target.prompts.clone()),
                mcp_servers: Set(target.mcp_servers.clone()),
                hash: Set(target.hash.clone()),
                deleted_at: Set(None),
                ..Default::default()
            };
            revert_am
                .insert(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("insert revert version: {e}")))?;

            let saved_model = if let Some(existing) = mcp_config_entity::Entity::find()
                .filter(mcp_config_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_entity::Column::Name.eq(&name))
                .one(&txn)
                .await
                .map_err(|e| StoreError::Internal(format!("query mcp_config for activate: {e}")))?
            {
                let mut am: mcp_config_entity::ActiveModel = existing.into();
                am.updated_at = Set(Some(now));
                am.deleted_at = Set(None);
                am.routers = Set(target.routers.clone());
                am.servers = Set(target.servers.clone());
                am.tools = Set(target.tools.clone());
                am.prompts = Set(target.prompts.clone());
                am.mcp_servers = Set(target.mcp_servers.clone());
                am.update(&txn)
                    .await
                    .map_err(|e| StoreError::Internal(format!("update mcp_config on activate: {e}")))?
            } else {
                let am = mcp_config_entity::ActiveModel {
                    name: Set(name.clone()),
                    tenant: Set(tenant.clone()),
                    created_at: Set(Some(now)),
                    updated_at: Set(Some(now)),
                    routers: Set(target.routers.clone()),
                    servers: Set(target.servers.clone()),
                    tools: Set(target.tools.clone()),
                    prompts: Set(target.prompts.clone()),
                    mcp_servers: Set(target.mcp_servers.clone()),
                    deleted_at: Set(None),
                    ..Default::default()
                };
                am.insert(&txn)
                    .await
                    .map_err(|e| StoreError::Internal(format!("insert mcp_config on activate: {e}")))?
            };

            upsert_active_version_in_txn(&txn, &tenant, &name, next_ver, now, None).await?;

            txn.commit()
                .await
                .map_err(|e| StoreError::Internal(format!("commit txn: {e}")))?;
            model_to_cfg(saved_model)
        })
    }

    fn clear_history(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<u64, StoreError>> {
        let tenant = tenant_or_default(tenant);
        let name = name.to_string();
        Box::pin(async move {
            let active_ver = active_version_entity::Entity::find()
                .filter(active_version_entity::Column::Tenant.eq(&tenant))
                .filter(active_version_entity::Column::Name.eq(&name))
                .filter(active_version_entity::Column::DeletedAt.is_null())
                .one(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("query active_version: {e}")))?
                .map(|av| av.version);

            let mut query = mcp_config_version_entity::Entity::delete_many()
                .filter(mcp_config_version_entity::Column::Tenant.eq(&tenant))
                .filter(mcp_config_version_entity::Column::Name.eq(&name))
                .filter(mcp_config_version_entity::Column::DeletedAt.is_null());
            if let Some(av) = active_ver {
                query = query.filter(mcp_config_version_entity::Column::Version.ne(av));
            }
            let res = query
                .exec(&self.db)
                .await
                .map_err(|e| StoreError::Internal(format!("clear config history: {e}")))?;
            Ok(res.rows_affected)
        })
    }
}
