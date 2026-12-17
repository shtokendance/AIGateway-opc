use std::collections::HashMap;

use chrono::Utc;
use mcp_config::app::DatabaseConfig;
use sea_orm::sea_query::{Alias, ColumnDef, Index, IndexCreateStatement, Table};
use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbBackend, Statement, Value as SeaValue,
};
use sha2::{Digest, Sha256};

/// Summary returned by [`run_migrations`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied: Vec<String>,
    pub skipped: Vec<String>,
}

/// Read-only status entry returned by [`migration_status`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationStatus {
    pub version: String,
    pub description: String,
    pub applied: bool,
    pub applied_at: Option<String>,
}

struct MigrationDef {
    version: &'static str,
    description: &'static str,
}

const MIGRATIONS: &[MigrationDef] = &[
    MigrationDef {
        version: "20250101_0001_initial_unla_schema",
        description: "Create 8 Unla native tables (mcp_configs, mcp_config_versions, active_versions, users, tenants, user_tenants, sessions, messages), chat_settings, and indexes",
    },
    MigrationDef {
        version: "20250601_0002_prompts_and_chat_reasoning",
        description: "Add prompts column to mcp_configs/mcp_config_versions and reasoning_content column to messages",
    },
    MigrationDef {
        version: "20261207_0003_tenant_jwt_secret_key",
        description: "Add jwt_secret_key column to tenants for per-tenant data-plane JWT verification",
    },
];

fn migration_checksum(m: &MigrationDef) -> String {
    let mut h = Sha256::new();
    h.update(m.version.as_bytes());
    h.update(b":");
    h.update(m.description.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Connect to the database specified by `cfg` (creating SQLite parent dirs if needed).
///
/// Uses a single-connection pool (`max_connections(1)`) so session-scoped advisory locks
/// (`pg_advisory_lock` on PostgreSQL, `GET_LOCK` on MySQL) are acquired, held during DDL,
/// and released on the exact same database session.
pub async fn connect_for_migration(cfg: &DatabaseConfig) -> Result<DatabaseConnection, String> {
    cfg.ensure_sqlite_parent_dir()
        .map_err(|e| format!("create sqlite parent dir: {e}"))?;
    let url = cfg.connection_url();
    let mut opt = ConnectOptions::new(url);
    opt.sqlx_logging(false).max_connections(1);
    Database::connect(opt)
        .await
        .map_err(|e| format!("db connect ({}): {e}", cfg.db_type))
}

/// Acquire a cross-process advisory lock on PostgreSQL / MySQL so concurrent K8s initContainers
/// or multi-replica startups never race on DDL.
async fn acquire_migration_lock(db: &DatabaseConnection) -> Result<(), String> {
    match db.get_database_backend() {
        DbBackend::Postgres => {
            db.execute(Statement::from_string(
                DbBackend::Postgres,
                "SELECT pg_advisory_lock(78912345)".to_string(),
            ))
            .await
            .map_err(|e| format!("acquire postgres advisory lock: {e}"))?;
        }
        DbBackend::MySql => {
            let row = db
                .query_one(Statement::from_string(
                    DbBackend::MySql,
                    "SELECT GET_LOCK('bl_mcp_gateway_migrate', 30) AS acquired".to_string(),
                ))
                .await
                .map_err(|e| format!("acquire mysql advisory lock: {e}"))?;
            let acquired: i64 = row
                .and_then(|r| {
                    r.try_get::<i64>("", "acquired")
                        .or_else(|_| r.try_get::<i32>("", "acquired").map(i64::from))
                        .ok()
                })
                .unwrap_or(0);
            if acquired != 1 {
                return Err("timed out acquiring mysql migration lock".into());
            }
        }
        DbBackend::Sqlite => {}
    }
    Ok(())
}

async fn release_migration_lock(db: &DatabaseConnection) {
    match db.get_database_backend() {
        DbBackend::Postgres => {
            let _ = db
                .execute(Statement::from_string(
                    DbBackend::Postgres,
                    "SELECT pg_advisory_unlock(78912345)".to_string(),
                ))
                .await;
        }
        DbBackend::MySql => {
            let _ = db
                .execute(Statement::from_string(
                    DbBackend::MySql,
                    "SELECT RELEASE_LOCK('bl_mcp_gateway_migrate')".to_string(),
                ))
                .await;
        }
        DbBackend::Sqlite => {}
    }
}

async fn ensure_schema_migrations_table(db: &DatabaseConnection) -> Result<(), String> {
    let backend = db.get_database_backend();
    let tbl = Table::create()
        .table(Alias::new("schema_migrations"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("version"))
                .string_len(64)
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(Alias::new("description"))
                .string_len(255)
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("checksum")).string_len(64).not_null())
        .col(
            ColumnDef::new(Alias::new("applied_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .to_owned();
    db.execute(backend.build(&tbl))
        .await
        .map_err(|e| format!("create schema_migrations table: {e}"))?;
    Ok(())
}

async fn query_applied_versions(db: &DatabaseConnection) -> Result<HashMap<String, String>, String> {
    let backend = db.get_database_backend();
    let rows = match db
        .query_all(Statement::from_string(
            backend,
            "SELECT version, applied_at FROM schema_migrations".to_string(),
        ))
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let msg = e.to_string().to_ascii_lowercase();
            if msg.contains("no such table")
                || msg.contains("doesn't exist")
                || msg.contains("does not exist")
            {
                return Ok(HashMap::new());
            }
            return Err(format!("query schema_migrations: {e}"));
        }
    };
    let mut map = HashMap::new();
    for row in rows {
        let ver: String = row.try_get("", "version").unwrap_or_default();
        let applied_at: String = row
            .try_get::<chrono::DateTime<Utc>>("", "applied_at")
            .map(|d| d.to_rfc3339())
            .or_else(|_| row.try_get::<String>("", "applied_at"))
            .unwrap_or_default();
        if !ver.is_empty() {
            map.insert(ver, applied_at);
        }
    }
    Ok(map)
}

async fn record_migration_applied(db: &DatabaseConnection, m: &MigrationDef) -> Result<(), String> {
    let backend = db.get_database_backend();
    let now = Utc::now();
    let checksum = migration_checksum(m);
    let sql = match backend {
        DbBackend::Postgres => {
            "INSERT INTO schema_migrations (version, description, checksum, applied_at) VALUES ($1, $2, $3, $4) ON CONFLICT (version) DO NOTHING"
        }
        DbBackend::MySql => {
            "INSERT IGNORE INTO schema_migrations (version, description, checksum, applied_at) VALUES (?, ?, ?, ?)"
        }
        DbBackend::Sqlite => {
            "INSERT OR IGNORE INTO schema_migrations (version, description, checksum, applied_at) VALUES (?, ?, ?, ?)"
        }
    };
    let stmt = Statement::from_sql_and_values(
        backend,
        sql,
        vec![
            SeaValue::String(Some(Box::new(m.version.to_string()))),
            SeaValue::String(Some(Box::new(m.description.to_string()))),
            SeaValue::String(Some(Box::new(checksum))),
            SeaValue::ChronoDateTimeUtc(Some(Box::new(now))),
        ],
    );
    db.execute(stmt)
        .await
        .map_err(|e| format!("record migration '{}': {e}", m.version))?;
    Ok(())
}

/// Cross-dialect safe `ALTER TABLE ADD COLUMN` compatible with SQLite, PostgreSQL, AND Oracle MySQL 5.7/8.0+.
///
/// Unlike `sea_query::TableAlterStatement::add_column_if_not_exists` (which emits MariaDB-only
/// `ADD COLUMN IF NOT EXISTS` syntax that causes syntax errors on Oracle MySQL 8.0), this helper
/// emits standard `ADD COLUMN` on MySQL/SQLite and ignores ONLY duplicate-column errors while
/// propagating real errors (e.g. permission denied, syntax error, connection drop).
pub async fn add_column_if_missing(
    db: &DatabaseConnection,
    table: &str,
    col_def: ColumnDef,
) -> Result<(), String> {
    let backend = db.get_database_backend();
    let mut alter = Table::alter();
    alter.table(Alias::new(table));
    if backend == DbBackend::Postgres {
        alter.add_column_if_not_exists(col_def);
    } else {
        alter.add_column(col_def);
    }
    match db.execute(backend.build(&alter)).await {
        Ok(_) => Ok(()),
        Err(e) => {
            let msg = e.to_string().to_ascii_lowercase();
            if msg.contains("duplicate column")
                || msg.contains("already exists")
                || msg.contains("1060")
                || msg.contains("42701")
            {
                Ok(())
            } else {
                Err(format!("alter table '{table}' add column: {e}"))
            }
        }
    }
}

async fn create_index_if_missing(db: &DatabaseConnection, idx: IndexCreateStatement) -> Result<(), String> {
    let backend = db.get_database_backend();
    match db.execute(backend.build(&idx)).await {
        Ok(_) => Ok(()),
        Err(e) => {
            let msg = e.to_string().to_ascii_lowercase();
            if msg.contains("duplicate key name")
                || msg.contains("already exists")
                || msg.contains("1061")
                || msg.contains("42p07")
            {
                Ok(())
            } else {
                Err(format!("create index: {e}"))
            }
        }
    }
}

/// Inspect migration status without mutating the database.
pub async fn migration_status(db: &DatabaseConnection) -> Result<Vec<MigrationStatus>, String> {
    let applied = query_applied_versions(db).await?;
    Ok(MIGRATIONS
        .iter()
        .map(|m| {
            let ts = applied.get(m.version).cloned();
            MigrationStatus {
                version: m.version.to_string(),
                description: m.description.to_string(),
                applied: ts.is_some(),
                applied_at: ts,
            }
        })
        .collect())
}

/// Execute all pending versioned migrations against `db` safely across SQLite, PostgreSQL, and MySQL.
///
/// For PostgreSQL and MySQL, pass a single-connection pool (such as one created via
/// [`connect_for_migration`]) or use [`run_migrations_if_needed`] so session-scoped advisory locks
/// stay pinned to a single database session.
pub async fn run_migrations(db: &DatabaseConnection) -> Result<MigrationReport, String> {
    let applied = query_applied_versions(db).await?;
    if MIGRATIONS.iter().all(|m| applied.contains_key(m.version)) {
        return Ok(MigrationReport {
            applied: Vec::new(),
            skipped: MIGRATIONS.iter().map(|m| m.version.to_string()).collect(),
        });
    }
    acquire_migration_lock(db).await?;
    let result = run_migrations_locked(db).await;
    release_migration_lock(db).await;
    result
}

/// Fast-path migration entry point for long-lived connection pools (`DbStore`, `AuthStore`, `ChatStore`).
///
/// Performs a read-only check on `existing_db` first; if all migrations are already applied, returns
/// immediately with zero lock contention and zero extra connections. Otherwise, on PostgreSQL/MySQL
/// it opens a dedicated single-connection handle (`max_connections(1)`) so advisory locks and DDL
/// share one session, then closes it cleanly. On SQLite (including `:memory:`), it reuses `existing_db`.
pub async fn run_migrations_if_needed(
    cfg: &DatabaseConfig,
    existing_db: &DatabaseConnection,
) -> Result<MigrationReport, String> {
    let applied = query_applied_versions(existing_db).await?;
    if MIGRATIONS.iter().all(|m| applied.contains_key(m.version)) {
        return Ok(MigrationReport {
            applied: Vec::new(),
            skipped: MIGRATIONS.iter().map(|m| m.version.to_string()).collect(),
        });
    }
    if existing_db.get_database_backend() == DbBackend::Sqlite {
        return run_migrations(existing_db).await;
    }
    let mig_db = connect_for_migration(cfg).await?;
    let res = run_migrations(&mig_db).await;
    let _ = mig_db.close().await;
    res
}

async fn run_migrations_locked(db: &DatabaseConnection) -> Result<MigrationReport, String> {
    ensure_schema_migrations_table(db).await?;
    let applied = query_applied_versions(db).await?;
    let mut report = MigrationReport::default();

    for m in MIGRATIONS {
        if applied.contains_key(m.version) {
            report.skipped.push(m.version.to_string());
            continue;
        }
        match m.version {
            "20250101_0001_initial_unla_schema" => migrate_0001_initial_unla_schema(db).await?,
            "20250601_0002_prompts_and_chat_reasoning" => migrate_0002_prompts_and_chat_reasoning(db).await?,
            "20261207_0003_tenant_jwt_secret_key" => migrate_0003_tenant_jwt_secret_key(db).await?,
            other => return Err(format!("unknown migration version: {other}")),
        }
        record_migration_applied(db, m).await?;
        report.applied.push(m.version.to_string());
    }

    Ok(report)
}

async fn migrate_0001_initial_unla_schema(db: &DatabaseConnection) -> Result<(), String> {
    let backend = db.get_database_backend();

    let mcp_configs_tbl = Table::create()
        .table(Alias::new("mcp_configs"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("name")).string_len(50).not_null())
        .col(
            ColumnDef::new(Alias::new("tenant"))
                .string_len(50)
                .not_null()
                .default(""),
        )
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("updated_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("routers")).text().not_null())
        .col(ColumnDef::new(Alias::new("servers")).text().not_null())
        .col(ColumnDef::new(Alias::new("tools")).text().not_null())
        .col(ColumnDef::new(Alias::new("prompts")).text().null())
        .col(ColumnDef::new(Alias::new("mcp_servers")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("deleted_at"))
                .timestamp_with_time_zone()
                .null(),
        )
        .to_owned();

    let mcp_versions_tbl = Table::create()
        .table(Alias::new("mcp_config_versions"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("name")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("tenant")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("version")).big_integer().not_null())
        .col(ColumnDef::new(Alias::new("action_type")).text().not_null())
        .col(ColumnDef::new(Alias::new("created_by")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("routers")).text().not_null())
        .col(ColumnDef::new(Alias::new("servers")).text().not_null())
        .col(ColumnDef::new(Alias::new("tools")).text().not_null())
        .col(ColumnDef::new(Alias::new("prompts")).text().null())
        .col(ColumnDef::new(Alias::new("mcp_servers")).text().not_null())
        .col(ColumnDef::new(Alias::new("hash")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("deleted_at"))
                .timestamp_with_time_zone()
                .null(),
        )
        .to_owned();

    let active_versions_tbl = Table::create()
        .table(Alias::new("active_versions"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("tenant")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("name")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("version")).big_integer().not_null())
        .col(
            ColumnDef::new(Alias::new("updated_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("deleted_at"))
                .timestamp_with_time_zone()
                .null(),
        )
        .to_owned();

    let users_tbl = Table::create()
        .table(Alias::new("users"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("username")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("password")).text().not_null())
        .col(
            ColumnDef::new(Alias::new("role"))
                .string_len(191)
                .not_null()
                .default("normal"),
        )
        .col(
            ColumnDef::new(Alias::new("is_active"))
                .boolean()
                .not_null()
                .default(true),
        )
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("updated_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .to_owned();

    let tenants_tbl = Table::create()
        .table(Alias::new("tenants"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("name")).string_len(50).not_null())
        .col(ColumnDef::new(Alias::new("prefix")).string_len(50).not_null())
        .col(
            ColumnDef::new(Alias::new("description"))
                .string_len(255)
                .not_null()
                .default(""),
        )
        .col(
            ColumnDef::new(Alias::new("is_active"))
                .boolean()
                .not_null()
                .default(true),
        )
        .col(ColumnDef::new(Alias::new("jwt_secret_key")).text().null())
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("updated_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .to_owned();

    let user_tenants_tbl = Table::create()
        .table(Alias::new("user_tenants"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("user_id")).big_integer().not_null())
        .col(ColumnDef::new(Alias::new("tenant_id")).big_integer().not_null())
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("updated_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .to_owned();

    let sessions_tbl = Table::create()
        .table(Alias::new("sessions"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .string_len(64)
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(Alias::new("created_at"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(
            ColumnDef::new(Alias::new("title"))
                .string_len(255)
                .not_null()
                .default("New Chat"),
        )
        .to_owned();

    let messages_tbl = Table::create()
        .table(Alias::new("messages"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("id"))
                .string_len(64)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("session_id")).string_len(64).not_null())
        .col(ColumnDef::new(Alias::new("content")).text().not_null())
        .col(ColumnDef::new(Alias::new("sender")).string_len(50).not_null())
        .col(
            ColumnDef::new(Alias::new("timestamp"))
                .timestamp_with_time_zone()
                .not_null(),
        )
        .col(ColumnDef::new(Alias::new("reasoning_content")).text().null())
        .col(ColumnDef::new(Alias::new("tool_calls")).text().null())
        .col(ColumnDef::new(Alias::new("tool_result")).text().null())
        .to_owned();

    let chat_settings_tbl = Table::create()
        .table(Alias::new("chat_settings"))
        .if_not_exists()
        .col(
            ColumnDef::new(Alias::new("k"))
                .string_len(128)
                .not_null()
                .primary_key(),
        )
        .col(ColumnDef::new(Alias::new("v")).text().not_null())
        .to_owned();

    for stmt in [
        mcp_configs_tbl,
        mcp_versions_tbl,
        active_versions_tbl,
        users_tbl,
        tenants_tbl,
        user_tenants_tbl,
        sessions_tbl,
        messages_tbl,
        chat_settings_tbl,
    ] {
        db.execute(backend.build(&stmt))
            .await
            .map_err(|e| format!("migrate_0001 create table: {e}"))?;
    }

    let idxs = [
        Index::create()
            .if_not_exists()
            .name("idx_name_tenant")
            .table(Alias::new("mcp_configs"))
            .col(Alias::new("tenant"))
            .col(Alias::new("name"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_name_tenant_version")
            .table(Alias::new("mcp_config_versions"))
            .col(Alias::new("name"))
            .col(Alias::new("tenant"))
            .col(Alias::new("version"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_tenant_name")
            .table(Alias::new("active_versions"))
            .col(Alias::new("tenant"))
            .col(Alias::new("name"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_users_username")
            .table(Alias::new("users"))
            .col(Alias::new("username"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_tenants_name")
            .table(Alias::new("tenants"))
            .col(Alias::new("name"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_tenants_prefix")
            .table(Alias::new("tenants"))
            .col(Alias::new("prefix"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_user_tenant")
            .table(Alias::new("user_tenants"))
            .col(Alias::new("user_id"))
            .col(Alias::new("tenant_id"))
            .unique()
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_messages_session_id")
            .table(Alias::new("messages"))
            .col(Alias::new("session_id"))
            .to_owned(),
        Index::create()
            .if_not_exists()
            .name("idx_messages_timestamp")
            .table(Alias::new("messages"))
            .col(Alias::new("timestamp"))
            .to_owned(),
    ];
    for idx in idxs {
        create_index_if_missing(db, idx).await?;
    }
    Ok(())
}

async fn migrate_0002_prompts_and_chat_reasoning(db: &DatabaseConnection) -> Result<(), String> {
    add_column_if_missing(
        db,
        "mcp_configs",
        ColumnDef::new(Alias::new("prompts")).text().null().to_owned(),
    )
    .await?;
    add_column_if_missing(
        db,
        "mcp_config_versions",
        ColumnDef::new(Alias::new("prompts")).text().null().to_owned(),
    )
    .await?;
    add_column_if_missing(
        db,
        "messages",
        ColumnDef::new(Alias::new("reasoning_content"))
            .text()
            .null()
            .to_owned(),
    )
    .await?;
    Ok(())
}

async fn migrate_0003_tenant_jwt_secret_key(db: &DatabaseConnection) -> Result<(), String> {
    add_column_if_missing(
        db,
        "tenants",
        ColumnDef::new(Alias::new("jwt_secret_key"))
            .text()
            .null()
            .to_owned(),
    )
    .await?;
    Ok(())
}
