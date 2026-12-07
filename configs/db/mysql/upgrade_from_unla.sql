-- Incremental MySQL 5.7 / 8.0 / 8.4+ upgrade script for an existing AmoyLab/Unla database.
--
-- Notes for DBAs:
--   1. Oracle MySQL does not support `ADD COLUMN IF NOT EXISTS`. If your existing Unla schema
--      already includes `prompts` or `reasoning_content`, skip the corresponding ALTER statement
--      (or run `bl-mcp-gateway migrate up --conf <yaml>`, which checks and skips existing columns).
--   2. After applying this script, `bl-mcp-gateway` can be started with `--skip-migrate`
--      (or `SKIP_AUTO_MIGRATE=true` / `database.auto_migrate: false`) using a least-privilege
--      application DB account without DDL permissions.

-- Migration 20250101_0001_initial_unla_schema (supplementary table)
CREATE TABLE IF NOT EXISTS `chat_settings` (
    `k` varchar(128) NOT NULL,
    `v` text NOT NULL,
    PRIMARY KEY (`k`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

-- Migration 20250601_0002_prompts_and_chat_reasoning
ALTER TABLE `mcp_configs` ADD COLUMN `prompts` text DEFAULT NULL AFTER `tools`;
ALTER TABLE `mcp_config_versions` ADD COLUMN `prompts` text DEFAULT NULL AFTER `tools`;
ALTER TABLE `messages` ADD COLUMN `reasoning_content` text DEFAULT NULL AFTER `timestamp`;

-- Migration 20261207_0003_tenant_jwt_secret_key
ALTER TABLE `tenants` ADD COLUMN `jwt_secret_key` text DEFAULT NULL AFTER `is_active`;

-- Record applied versions in schema_migrations
CREATE TABLE IF NOT EXISTS `schema_migrations` (
    `version` varchar(64) NOT NULL,
    `description` varchar(255) NOT NULL,
    `checksum` varchar(64) NOT NULL,
    `applied_at` datetime(3) NOT NULL,
    PRIMARY KEY (`version`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

INSERT IGNORE INTO `schema_migrations` (`version`, `description`, `checksum`, `applied_at`) VALUES
    (
        '20250101_0001_initial_unla_schema',
        'Create 8 Unla native tables (mcp_configs, mcp_config_versions, active_versions, users, tenants, user_tenants, sessions, messages), chat_settings, and indexes',
        '27c87e5d950212e1b8e677d9a5ccb7b5af2bd593d2642c0447089283b05b6b01',
        UTC_TIMESTAMP(3)
    ),
    (
        '20250601_0002_prompts_and_chat_reasoning',
        'Add prompts column to mcp_configs/mcp_config_versions and reasoning_content column to messages',
        'fb82f0bfd08953909c32aa1f842cb586a1f1b1df9d03f713f9b808a09ad98f16',
        UTC_TIMESTAMP(3)
    ),
    (
        '20261207_0003_tenant_jwt_secret_key',
        'Add jwt_secret_key column to tenants for per-tenant data-plane JWT verification',
        '93f5632fd5b677d12fc45c7ce9592b634924edd9c2424c0bf801190b44e3860b',
        UTC_TIMESTAMP(3)
    );
