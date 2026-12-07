-- bl-mcp-gateway fresh-install schema for MySQL 5.7 / 8.0 / 8.4+
-- 1:1 compatible with AmoyLab/Unla native tables plus bl-mcp-gateway extensions:
--   - mcp_configs.prompts, mcp_config_versions.prompts
--   - messages.reasoning_content, chat_settings
--   - tenants.jwt_secret_key (per-tenant data-plane JWT verification)
--   - schema_migrations (versioned migration tracking)

CREATE TABLE IF NOT EXISTS `active_versions` (
    `id` bigint unsigned NOT NULL AUTO_INCREMENT,
    `tenant` varchar(50) NOT NULL,
    `name` varchar(50) NOT NULL,
    `version` bigint NOT NULL,
    `updated_at` datetime(3) NOT NULL,
    `deleted_at` datetime(3) DEFAULT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_tenant_name` (`tenant`, `name`),
    KEY `idx_active_versions_deleted_at` (`deleted_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `mcp_config_versions` (
    `id` bigint NOT NULL AUTO_INCREMENT,
    `name` varchar(50) NOT NULL,
    `tenant` varchar(50) NOT NULL,
    `version` bigint NOT NULL,
    `action_type` longtext NOT NULL,
    `created_by` longtext,
    `created_at` datetime(3) NOT NULL,
    `routers` text NOT NULL,
    `servers` text NOT NULL,
    `tools` text NOT NULL,
    `prompts` text DEFAULT NULL,
    `mcp_servers` text NOT NULL,
    `hash` longtext NOT NULL,
    `deleted_at` datetime(3) DEFAULT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_name_tenant_version` (`name`, `tenant`, `version`),
    KEY `idx_mcp_config_versions_deleted_at` (`deleted_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `mcp_configs` (
    `id` bigint NOT NULL AUTO_INCREMENT,
    `name` varchar(50) NOT NULL,
    `tenant` varchar(50) NOT NULL DEFAULT '',
    `created_at` datetime(3) NOT NULL,
    `updated_at` datetime(3) NOT NULL,
    `routers` text NOT NULL,
    `servers` text NOT NULL,
    `tools` text NOT NULL,
    `prompts` text DEFAULT NULL,
    `mcp_servers` text NOT NULL,
    `deleted_at` datetime(3) DEFAULT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_name_tenant` (`tenant`, `name`),
    KEY `idx_mcp_configs_deleted_at` (`deleted_at`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `messages` (
    `id` varchar(64) NOT NULL,
    `session_id` varchar(64) NOT NULL,
    `content` text NOT NULL,
    `sender` varchar(50) NOT NULL,
    `timestamp` datetime(3) NOT NULL,
    `reasoning_content` text DEFAULT NULL,
    `tool_calls` text DEFAULT NULL,
    `tool_result` text DEFAULT NULL,
    PRIMARY KEY (`id`),
    KEY `idx_messages_timestamp` (`timestamp`),
    KEY `idx_messages_session_id` (`session_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `sessions` (
    `id` varchar(64) NOT NULL,
    `created_at` datetime(3) NOT NULL,
    `title` varchar(255) NOT NULL DEFAULT 'New Chat',
    PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `chat_settings` (
    `k` varchar(128) NOT NULL,
    `v` text NOT NULL,
    PRIMARY KEY (`k`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `tenants` (
    `id` bigint unsigned NOT NULL AUTO_INCREMENT,
    `name` varchar(50) NOT NULL,
    `prefix` varchar(50) NOT NULL,
    `description` varchar(255) NOT NULL DEFAULT '',
    `is_active` tinyint(1) NOT NULL DEFAULT '1',
    `jwt_secret_key` text DEFAULT NULL,
    `created_at` datetime(3) NOT NULL,
    `updated_at` datetime(3) NOT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_tenants_name` (`name`),
    UNIQUE KEY `idx_tenants_prefix` (`prefix`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `user_tenants` (
    `id` bigint unsigned NOT NULL AUTO_INCREMENT,
    `user_id` bigint unsigned NOT NULL,
    `tenant_id` bigint unsigned NOT NULL,
    `created_at` datetime(3) NOT NULL,
    `updated_at` datetime(3) NOT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_user_tenant` (`user_id`, `tenant_id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

CREATE TABLE IF NOT EXISTS `users` (
    `id` bigint unsigned NOT NULL AUTO_INCREMENT,
    `username` varchar(50) NOT NULL,
    `password` longtext NOT NULL,
    `role` varchar(191) NOT NULL DEFAULT 'normal',
    `is_active` tinyint(1) NOT NULL DEFAULT '1',
    `created_at` datetime(3) NOT NULL,
    `updated_at` datetime(3) NOT NULL,
    PRIMARY KEY (`id`),
    UNIQUE KEY `idx_users_username` (`username`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_general_ci;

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
