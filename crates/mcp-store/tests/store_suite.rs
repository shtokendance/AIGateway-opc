use mcp_config::mcp::MCPConfig;
use mcp_store::state::{HotState, StateSnapshot};
use mcp_store::store::{ConfigStore, DiskStore, MemoryStore};

#[tokio::test]
async fn memory_store_crud_versioning_and_hot_reload() {
    let store = MemoryStore::new();
    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let mut cfg = MCPConfig::from_yaml(yaml).unwrap();

    store.create(cfg.clone(), "admin").await.unwrap();
    let list = store.list(Some("default")).await.unwrap();
    assert_eq!(list.len(), 1);

    // Update with identical content -> hash dedup skips creating a duplicate version (`db.go:258-265`)
    store.update(cfg.clone(), "admin").await.unwrap();
    assert_eq!(
        store.list_versions("default", "mock-server").await.unwrap().len(),
        1
    );

    // Update config -> creates version 2; list_versions is sorted version DESC (`db.go:382`)
    cfg.servers[0].description = "Updated description".into();
    store.update(cfg.clone(), "admin").await.unwrap();

    let versions = store.list_versions("default", "mock-server").await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version, 2);
    assert!(versions[0].is_active);
    assert_eq!(versions[1].version, 1);
    assert!(!versions[1].is_active);
    assert!(!versions[0].created_at.is_empty());

    // Delete -> active list is empty, ALL versions have is_active=false (`db.go:356-365`),
    // list_all_including_deleted still includes it, revert restores it
    store.delete("default", "mock-server", "admin").await.unwrap();
    assert!(store.list(Some("default")).await.unwrap().is_empty());
    let vers_after_del = store.list_versions("default", "mock-server").await.unwrap();
    assert_eq!(vers_after_del.len(), 3);
    assert_eq!(vers_after_del[0].action_type, "Delete");
    assert!(vers_after_del.iter().all(|v| !v.is_active));

    let all = store.list_all_including_deleted(Some("default")).await.unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].deleted_at.is_some());

    // Rollback to version 1 -> restores config with original description
    let reverted = store
        .activate_version("default", "mock-server", 1, "admin")
        .await
        .unwrap();
    assert_eq!(reverted.servers[0].description, "Mock User Service");
    assert!(reverted.deleted_at.is_none());

    // Delete again and re-create -> continues version numbering (`db.go:80-156`)
    let orig_created = reverted.created_at.clone();
    store.delete("default", "mock-server", "admin").await.unwrap();
    let mut recreated_cfg = reverted.clone();
    recreated_cfg.created_at = None;
    store.create(recreated_cfg, "admin").await.unwrap();
    let recreated = store.get("default", "mock-server").await.unwrap().unwrap();
    assert_eq!(recreated.created_at, orig_created);
    let vers_recreated = store.list_versions("default", "mock-server").await.unwrap();
    assert_eq!(vers_recreated[0].version, 6);
    assert_eq!(vers_recreated[0].action_type, "Create");
    assert!(vers_recreated[0].is_active);

    let hot = HotState::new(StateSnapshot::build(&[reverted]));
    let snap = hot.snapshot();
    assert!(snap.match_prefix("/gateway/user/mcp").is_some());
}

#[tokio::test]
async fn disk_store_persists_and_reloads_yaml_files() {
    let dir = std::env::temp_dir().join(format!("bl_mcp_store_test_{}", std::process::id()));
    let _ = tokio::fs::remove_dir_all(&dir).await;

    let store = DiskStore::open(&dir).await.unwrap();
    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let mut cfg = MCPConfig::from_yaml(yaml).unwrap();
    store.create(cfg.clone(), "alice").await.unwrap();
    cfg.servers[0].description = "Updated v2".into();
    store.update(cfg.clone(), "bob").await.unwrap();

    // Reopen from disk and verify config timestamps, real actors, SHA-256 hash, and full version history survive restart
    let reopened = DiskStore::open(&dir).await.unwrap();
    let got = reopened.get("default", "mock-server").await.unwrap().unwrap();
    assert!(got.created_at.as_deref().is_some_and(|s| !s.is_empty()));
    assert!(got.updated_at.as_deref().is_some_and(|s| !s.is_empty()));
    assert_eq!(got.servers[0].description, "Updated v2");

    let versions = reopened.list_versions("default", "mock-server").await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version, 2);
    assert_eq!(versions[0].created_by, "bob");
    assert_eq!(versions[0].hash.len(), 64);
    assert_eq!(versions[1].version, 1);
    assert_eq!(versions[1].created_by, "alice");

    // External manual edit on disk is picked up on list()
    let disk_path = dir.join("default__mock-server.yaml");
    let raw = tokio::fs::read_to_string(&disk_path).await.unwrap();
    let edited = raw.replace("Updated v2", "Edited externally");
    tokio::fs::write(&disk_path, edited).await.unwrap();
    let list = reopened.list(Some("default")).await.unwrap();
    assert_eq!(list[0].servers[0].description, "Edited externally");

    let _ = tokio::fs::remove_dir_all(&dir).await;
}

#[tokio::test]
async fn sqlite_db_store_crud_and_version_rollback() {
    use mcp_config::app::DatabaseConfig;
    use mcp_store::db::DbStore;

    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: ":memory:".into(),
        ..Default::default()
    };
    let store = DbStore::connect(&db_cfg, 5).await.unwrap();
    let yaml = include_str!("../../../configs/proxy-mock-server.yaml");
    let mut cfg = MCPConfig::from_yaml(yaml).unwrap();
    cfg.tenant = "default".into();
    store.create(cfg.clone(), "admin").await.unwrap();

    let got = store.get("default", &cfg.name).await.unwrap().unwrap();
    assert_eq!(got.name, cfg.name);

    // No-op update does not create duplicate version
    store.update(cfg.clone(), "admin").await.unwrap();
    assert_eq!(store.list_versions("default", &cfg.name).await.unwrap().len(), 1);

    let mut v2 = cfg.clone();
    v2.routers[0].prefix = "/gateway/v2".into();
    store.update(v2, "admin").await.unwrap();

    let versions = store.list_versions("default", &cfg.name).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version, 2);
    assert!(versions[0].is_active);
    assert!(!versions[1].is_active);

    // Delete leaves all versions inactive
    store.delete("default", &cfg.name, "admin").await.unwrap();
    let after_del = store.list_versions("default", &cfg.name).await.unwrap();
    assert_eq!(after_del.len(), 3);
    assert!(after_del.iter().all(|v| !v.is_active));

    let reverted = store
        .activate_version("default", &cfg.name, 1, "admin")
        .await
        .unwrap();
    assert_eq!(reverted.routers[0].prefix, cfg.routers[0].prefix);
}

#[tokio::test]
async fn go_unla_sqlite_drop_in_compatibility_for_mcp_configs() {
    use mcp_config::app::DatabaseConfig;
    use mcp_store::db::DbStore;
    use sea_orm::{ConnectionTrait, Database};

    let tmp_db = std::env::temp_dir().join(format!("bl_mcp_unla_compat_cfg_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_db);
    let url = format!("sqlite://{}?mode=rwc", tmp_db.display());

    // Seed SQLite using Go Unla's exact legacy DDL (note: NO `prompts` column, matching `base.sql`)
    // and Go GORM timestamp strings (`2026-12-05 14:25:13.123456+08:00`).
    let raw_db = Database::connect(&url).await.unwrap();
    raw_db
        .execute_unprepared(
            r#"
            CREATE TABLE mcp_configs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name VARCHAR(50),
                tenant VARCHAR(50) DEFAULT '',
                created_at DATETIME,
                updated_at DATETIME,
                routers TEXT,
                servers TEXT,
                tools TEXT,
                mcp_servers TEXT,
                deleted_at DATETIME
            );
            CREATE UNIQUE INDEX idx_name_tenant ON mcp_configs (tenant, name);

            CREATE TABLE mcp_config_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name VARCHAR(50),
                tenant VARCHAR(50),
                version INTEGER,
                action_type TEXT NOT NULL,
                created_by TEXT,
                created_at DATETIME,
                routers TEXT,
                servers TEXT,
                tools TEXT,
                mcp_servers TEXT,
                hash TEXT NOT NULL,
                deleted_at DATETIME
            );
            CREATE UNIQUE INDEX idx_name_tenant_version ON mcp_config_versions (name, tenant, version);

            CREATE TABLE active_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                tenant VARCHAR(50) NOT NULL,
                name VARCHAR(50) NOT NULL,
                version INTEGER NOT NULL,
                updated_at DATETIME NOT NULL,
                deleted_at DATETIME
            );
            CREATE UNIQUE INDEX idx_tenant_name ON active_versions (tenant, name);

            INSERT INTO mcp_configs (name, tenant, created_at, updated_at, routers, servers, tools, mcp_servers, deleted_at)
            VALUES (
                'legacy-svc',
                'default',
                '2026-12-05 14:25:13.123456+08:00',
                '2026-12-05 14:25:13+08:00',
                '[{"server":"legacy-svc","prefix":"/gateway/legacy"}]',
                '[{"name":"legacy-svc","description":"From Go Unla"}]',
                '[]',
                '[]',
                NULL
            );

            INSERT INTO mcp_config_versions (name, tenant, version, action_type, created_by, created_at, routers, servers, tools, mcp_servers, hash, deleted_at)
            VALUES (
                'legacy-svc',
                'default',
                1,
                'Create',
                'go-admin',
                '2026-12-05 14:25:13.123456+08:00',
                '[{"server":"legacy-svc","prefix":"/gateway/legacy"}]',
                '[{"name":"legacy-svc","description":"From Go Unla"}]',
                '[]',
                '[]',
                'legacyhash001',
                NULL
            );

            INSERT INTO active_versions (tenant, name, version, updated_at, deleted_at)
            VALUES ('default', 'legacy-svc', 1, '2026-12-05 14:25:13.123456+08:00', NULL);
            "#,
        )
        .await
        .unwrap();
    drop(raw_db);

    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: tmp_db.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let store = DbStore::connect(&db_cfg, 10).await.unwrap();

    // Reads legacy Go Unla row seamlessly (even with Go GORM timestamps and auto-added nullable `prompts`)
    let mut cfg = store
        .get("default", "legacy-svc")
        .await
        .unwrap()
        .expect("must load Go Unla config");
    assert_eq!(cfg.servers[0].description, "From Go Unla");
    assert_eq!(cfg.routers[0].prefix, "/gateway/legacy");
    assert!(
        cfg.created_at
            .as_deref()
            .is_some_and(|s| s.contains("2026-12-05"))
    );

    let v1 = store.list_versions("default", "legacy-svc").await.unwrap();
    assert_eq!(v1.len(), 1);
    assert_eq!(v1[0].created_by, "go-admin");
    assert!(v1[0].is_active);

    // Update -> version 2 becomes active
    cfg.servers[0].description = "Updated by Rust SeaORM".into();
    store.update(cfg.clone(), "rust-admin").await.unwrap();
    let v2 = store.list_versions("default", "legacy-svc").await.unwrap();
    assert_eq!(v2.len(), 2);
    assert_eq!(v2[0].version, 2);
    assert!(v2[0].is_active);
    assert!(!v2[1].is_active);
    assert_eq!(v2[0].hash.len(), 64);

    // Delete -> soft-deletes both `mcp_configs` and `active_versions`
    store.delete("default", "legacy-svc", "rust-admin").await.unwrap();
    assert!(store.get("default", "legacy-svc").await.unwrap().is_none());
    let after_del = store.list_versions("default", "legacy-svc").await.unwrap();
    assert_eq!(after_del.len(), 3);
    assert!(after_del.iter().all(|v| !v.is_active));

    // Activate version 1 -> restores original Go Unla config
    let restored = store
        .activate_version("default", "legacy-svc", 1, "rust-admin")
        .await
        .unwrap();
    assert_eq!(restored.servers[0].description, "From Go Unla");

    let _ = std::fs::remove_file(&tmp_db);
}

#[test]
fn universal_redis_topologies_and_notifier_builders() {
    use mcp_config::app::{NotifierConfig, RedisCommonConfig};
    use mcp_store::notifier::build_notifier;
    use mcp_store::redis_client::{UniversalRedis, split_redis_addrs};

    assert_eq!(
        split_redis_addrs("10.0.0.1:6379; 10.0.0.2:6379,10.0.0.3:6379"),
        vec!["10.0.0.1:6379", "10.0.0.2:6379", "10.0.0.3:6379"]
    );
    assert_eq!(split_redis_addrs("  "), vec!["127.0.0.1:6379"]);

    let single = UniversalRedis::from_config(&RedisCommonConfig {
        cluster_type: "single".into(),
        addr: "127.0.0.1:6379".into(),
        password: "secret".into(),
        db: 2,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(single.mode_name(), "single");

    let cluster = UniversalRedis::from_config(&RedisCommonConfig {
        cluster_type: "cluster".into(),
        addr: "10.0.0.1:7000;10.0.0.2:7001;10.0.0.3:7002".into(),
        username: "default".into(),
        password: "secret".into(),
        db: 1, // ignored in cluster mode, matching Unla
        ..Default::default()
    })
    .unwrap();
    assert_eq!(cluster.mode_name(), "cluster");

    let sentinel_missing_master = UniversalRedis::from_config(&RedisCommonConfig {
        cluster_type: "sentinel".into(),
        addr: "10.0.0.1:26379;10.0.0.2:26379".into(),
        ..Default::default()
    });
    assert!(sentinel_missing_master.is_err());

    let sentinel = UniversalRedis::from_config(&RedisCommonConfig {
        cluster_type: "sentinel".into(),
        addr: "10.0.0.1:26379;10.0.0.2:26379".into(),
        master_name: "mymaster".into(),
        sentinel_password: "spass".into(),
        password: "mpass".into(),
        db: 0,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(sentinel.mode_name(), "sentinel");

    // Verify build_notifier accepts single / cluster / sentinel in sender role
    for (ct, addr, master) in [
        ("single", "127.0.0.1:6379", ""),
        ("cluster", "10.0.0.1:7000;10.0.0.2:7001", ""),
        ("sentinel", "10.0.0.1:26379;10.0.0.2:26379", "mymaster"),
    ] {
        let cfg = NotifierConfig {
            role: "sender".into(),
            notifier_type: "redis".into(),
            redis: RedisCommonConfig {
                cluster_type: ct.into(),
                addr: addr.into(),
                master_name: master.into(),
                topic: "mcp-gateway:reload".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            build_notifier(&cfg).is_ok(),
            "redis notifier failed for cluster_type={ct}"
        );
    }
}

#[tokio::test]
async fn gjson_path_subset_and_redis_notifier_fail_fast_ping() {
    use mcp_config::app::{NotifierConfig, RedisCommonConfig};
    use mcp_store::api_store::extract_gjson_path;
    use mcp_store::notifier::build_notifier;
    use serde_json::json;

    // 1. `ApiStore` gjson path subset: nested keys, numeric array index, and `#` array projection
    let payload = json!({
        "data": [
            { "configs": [{ "name": "first" }] },
            { "configs": [{ "name": "second" }] }
        ],
        "items": [
            { "config": { "name": "srv-a" } },
            { "config": { "name": "srv-b" } }
        ]
    });
    let by_index = extract_gjson_path(&payload, "data.1.configs");
    assert_eq!(by_index[0]["name"], "second");

    let by_proj = extract_gjson_path(&payload, "items.#.config");
    let arr = by_proj.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["name"], "srv-a");
    assert_eq!(arr[1]["name"], "srv-b");

    // 2. RedisNotifier `check_connection()` fails fast against an unreachable port
    let cfg = NotifierConfig {
        role: "sender".into(),
        notifier_type: "redis".into(),
        redis: RedisCommonConfig {
            cluster_type: "single".into(),
            addr: "127.0.0.1:1".into(),
            topic: "mcp-gateway:reload".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let ntf = build_notifier(&cfg).unwrap();
    assert!(
        ntf.check_connection().await.is_err(),
        "expected fail-fast PING failure against unreachable Redis"
    );
}

#[tokio::test]
async fn tenant_auth_state_and_db_secret_loader_work_cleanly() {
    use mcp_config::app::DatabaseConfig;
    use mcp_store::tenant_auth::{DbTenantSecretLoader, TenantAuthState, TenantSecretLoader};
    use std::collections::HashMap;

    let state = TenantAuthState::default();
    assert!(state.get_secret("acme").is_none());

    let mut m = HashMap::new();
    m.insert("acme".into(), "secret-acme-32-bytes-long-value!".into());
    m.insert("blank".into(), "   ".into());
    state.reload(m);
    assert_eq!(
        state.get_secret("acme").as_deref(),
        Some("secret-acme-32-bytes-long-value!")
    );
    assert!(state.get_secret("blank").is_none());
    assert!(state.get_secret("other").is_none());

    // DbTenantSecretLoader gracefully returns empty map on DB with no `tenants` table yet
    let tmp = std::env::temp_dir().join(format!("bl_mcp_tenant_loader_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let db_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: tmp.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let loader = DbTenantSecretLoader::connect(&db_cfg).await.unwrap();
    assert!(loader.load_secrets().await.unwrap().is_empty());
    let _ = std::fs::remove_file(&tmp);
}

#[tokio::test]
async fn versioned_migration_lifecycle_idempotency_legacy_upgrade_and_skip_auto_migrate() {
    use mcp_config::app::DatabaseConfig;
    use mcp_store::db::DbStore;
    use mcp_store::migration::{connect_for_migration, migration_status, run_migrations};
    use sea_orm::{ConnectionTrait, Database, Statement};

    // 1. Fresh DB: read-only status reports 3 PENDING without creating `schema_migrations`
    let fresh_db_path = std::env::temp_dir().join(format!("bl_mcp_mig_fresh_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&fresh_db_path);
    let fresh_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: fresh_db_path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let conn = connect_for_migration(&fresh_cfg).await.unwrap();
    let before = migration_status(&conn).await.unwrap();
    assert_eq!(before.len(), 3);
    assert!(before.iter().all(|s| !s.applied && s.applied_at.is_none()));
    // Verify `migration_status` did NOT mutate the DB
    let tbl_check = conn
        .query_one(Statement::from_string(
            conn.get_database_backend(),
            "SELECT name FROM sqlite_master WHERE type='table' AND name='schema_migrations'",
        ))
        .await
        .unwrap();
    assert!(tbl_check.is_none(), "migration_status must be read-only");

    // 2. First `run_migrations` applies all 3; second `run_migrations` skips all 3
    let r1 = run_migrations(&conn).await.unwrap();
    assert_eq!(r1.applied.len(), 3);
    assert!(r1.skipped.is_empty());

    let after = migration_status(&conn).await.unwrap();
    assert!(
        after
            .iter()
            .all(|s| s.applied && s.applied_at.as_deref().is_some_and(|t| !t.is_empty()))
    );

    let r2 = run_migrations(&conn).await.unwrap();
    assert!(r2.applied.is_empty());
    assert_eq!(r2.skipped.len(), 3);
    let _ = conn.close().await;
    let _ = std::fs::remove_file(&fresh_db_path);

    // 3. Upgrade pre-existing legacy Go Unla DB missing `prompts`, `reasoning_content`, `jwt_secret_key`, `chat_settings`
    let legacy_path = std::env::temp_dir().join(format!("bl_mcp_mig_legacy_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&legacy_path);
    let legacy_url = format!("sqlite://{}?mode=rwc", legacy_path.display());
    let raw = Database::connect(&legacy_url).await.unwrap();
    raw.execute_unprepared(
        r#"
        CREATE TABLE mcp_configs (
            id INTEGER PRIMARY KEY AUTOINCREMENT, name VARCHAR(50), tenant VARCHAR(50) DEFAULT '',
            created_at DATETIME, updated_at DATETIME, routers TEXT, servers TEXT, tools TEXT, mcp_servers TEXT, deleted_at DATETIME
        );
        CREATE TABLE mcp_config_versions (
            id INTEGER PRIMARY KEY AUTOINCREMENT, name VARCHAR(50), tenant VARCHAR(50), version INTEGER,
            action_type TEXT NOT NULL, created_by TEXT, created_at DATETIME, routers TEXT, servers TEXT, tools TEXT, mcp_servers TEXT, hash TEXT NOT NULL, deleted_at DATETIME
        );
        CREATE TABLE active_versions (
            id INTEGER PRIMARY KEY AUTOINCREMENT, tenant VARCHAR(50) NOT NULL, name VARCHAR(50) NOT NULL,
            version INTEGER NOT NULL, updated_at DATETIME NOT NULL, deleted_at DATETIME
        );
        CREATE TABLE tenants (
            id INTEGER PRIMARY KEY AUTOINCREMENT, name VARCHAR(50), prefix VARCHAR(50), description VARCHAR(255),
            is_active BOOLEAN NOT NULL DEFAULT 1, created_at DATETIME, updated_at DATETIME
        );
        CREATE TABLE messages (
            id VARCHAR(64) PRIMARY KEY, session_id VARCHAR(64), content TEXT, sender VARCHAR(50),
            timestamp DATETIME, tool_calls TEXT, tool_result TEXT
        );
        INSERT INTO tenants (name, prefix, description, is_active, created_at, updated_at)
        VALUES ('acme', '/acme', 'Legacy tenant', 1, '2026-01-01 00:00:00Z', '2026-01-01 00:00:00Z');
        "#,
    )
    .await
    .unwrap();
    let _ = raw.close().await;

    let legacy_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: legacy_path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let legacy_conn = connect_for_migration(&legacy_cfg).await.unwrap();
    let r_legacy = run_migrations(&legacy_conn).await.unwrap();
    assert_eq!(r_legacy.applied.len(), 3);
    // Verify newly added columns and preserved data are readable
    let row = legacy_conn
        .query_one(Statement::from_string(
            legacy_conn.get_database_backend(),
            "SELECT name, jwt_secret_key FROM tenants WHERE name = 'acme'",
        ))
        .await
        .unwrap()
        .expect("legacy tenant row must be preserved");
    assert_eq!(row.try_get::<String>("", "name").unwrap(), "acme");
    assert_eq!(row.try_get::<Option<String>>("", "jwt_secret_key").unwrap(), None);
    legacy_conn
        .execute_unprepared("SELECT prompts FROM mcp_configs LIMIT 1; SELECT prompts FROM mcp_config_versions LIMIT 1; SELECT reasoning_content FROM messages LIMIT 1; SELECT k, v FROM chat_settings LIMIT 1;")
        .await
        .unwrap();
    let _ = legacy_conn.close().await;
    let _ = std::fs::remove_file(&legacy_path);

    // 4. `auto_migrate: Some(false)` skips DDL completely on connect
    let skip_path = std::env::temp_dir().join(format!("bl_mcp_mig_skip_{}.db", std::process::id()));
    let _ = std::fs::remove_file(&skip_path);
    let skip_cfg = DatabaseConfig {
        db_type: "sqlite".into(),
        dbname: skip_path.to_string_lossy().into_owned(),
        auto_migrate: Some(false),
        ..Default::default()
    };
    let skipped_store = DbStore::connect(&skip_cfg, 10).await.unwrap();
    assert!(
        skipped_store.list(None).await.is_err(),
        "with auto_migrate=false on an empty DB, tables must NOT be auto-created"
    );
    let skip_conn = connect_for_migration(&skip_cfg).await.unwrap();
    assert!(
        migration_status(&skip_conn)
            .await
            .unwrap()
            .iter()
            .all(|s| !s.applied)
    );
    let _ = skip_conn.close().await;
    let _ = std::fs::remove_file(&skip_path);
}
