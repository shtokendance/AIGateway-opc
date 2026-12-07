-- bl-mcp-gateway fresh-install schema for PostgreSQL 13+
-- 1:1 compatible with AmoyLab/Unla native tables plus bl-mcp-gateway extensions:
--   - mcp_configs.prompts, mcp_config_versions.prompts
--   - messages.reasoning_content, chat_settings
--   - tenants.jwt_secret_key (per-tenant data-plane JWT verification)
--   - schema_migrations (versioned migration tracking)

CREATE TABLE IF NOT EXISTS "active_versions" (
    "id" BIGSERIAL PRIMARY KEY,
    "tenant" VARCHAR(50) NOT NULL,
    "name" VARCHAR(50) NOT NULL,
    "version" BIGINT NOT NULL,
    "updated_at" TIMESTAMPTZ NOT NULL,
    "deleted_at" TIMESTAMPTZ NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_tenant_name" ON "active_versions" ("tenant", "name");
CREATE INDEX IF NOT EXISTS "idx_active_versions_deleted_at" ON "active_versions" ("deleted_at");

CREATE TABLE IF NOT EXISTS "mcp_config_versions" (
    "id" BIGSERIAL PRIMARY KEY,
    "name" VARCHAR(50) NOT NULL,
    "tenant" VARCHAR(50) NOT NULL,
    "version" BIGINT NOT NULL,
    "action_type" TEXT NOT NULL,
    "created_by" TEXT NOT NULL,
    "created_at" TIMESTAMPTZ NOT NULL,
    "routers" TEXT NOT NULL,
    "servers" TEXT NOT NULL,
    "tools" TEXT NOT NULL,
    "prompts" TEXT NULL,
    "mcp_servers" TEXT NOT NULL,
    "hash" TEXT NOT NULL,
    "deleted_at" TIMESTAMPTZ NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_name_tenant_version" ON "mcp_config_versions" ("name", "tenant", "version");
CREATE INDEX IF NOT EXISTS "idx_mcp_config_versions_deleted_at" ON "mcp_config_versions" ("deleted_at");

CREATE TABLE IF NOT EXISTS "mcp_configs" (
    "id" BIGSERIAL PRIMARY KEY,
    "name" VARCHAR(50) NOT NULL,
    "tenant" VARCHAR(50) NOT NULL DEFAULT '',
    "created_at" TIMESTAMPTZ NOT NULL,
    "updated_at" TIMESTAMPTZ NOT NULL,
    "routers" TEXT NOT NULL,
    "servers" TEXT NOT NULL,
    "tools" TEXT NOT NULL,
    "prompts" TEXT NULL,
    "mcp_servers" TEXT NOT NULL,
    "deleted_at" TIMESTAMPTZ NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_name_tenant" ON "mcp_configs" ("tenant", "name");
CREATE INDEX IF NOT EXISTS "idx_mcp_configs_deleted_at" ON "mcp_configs" ("deleted_at");

CREATE TABLE IF NOT EXISTS "sessions" (
    "id" VARCHAR(64) PRIMARY KEY,
    "created_at" TIMESTAMPTZ NOT NULL,
    "title" VARCHAR(255) NOT NULL DEFAULT 'New Chat'
);

CREATE TABLE IF NOT EXISTS "messages" (
    "id" VARCHAR(64) PRIMARY KEY,
    "session_id" VARCHAR(64) NOT NULL,
    "content" TEXT NOT NULL,
    "sender" VARCHAR(50) NOT NULL,
    "timestamp" TIMESTAMPTZ NOT NULL,
    "reasoning_content" TEXT NULL,
    "tool_calls" TEXT NULL,
    "tool_result" TEXT NULL
);
CREATE INDEX IF NOT EXISTS "idx_messages_session_id" ON "messages" ("session_id");
CREATE INDEX IF NOT EXISTS "idx_messages_timestamp" ON "messages" ("timestamp");

CREATE TABLE IF NOT EXISTS "chat_settings" (
    "k" VARCHAR(128) PRIMARY KEY,
    "v" TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS "tenants" (
    "id" BIGSERIAL PRIMARY KEY,
    "name" VARCHAR(50) NOT NULL,
    "prefix" VARCHAR(50) NOT NULL,
    "description" VARCHAR(255) NOT NULL DEFAULT '',
    "is_active" BOOLEAN NOT NULL DEFAULT TRUE,
    "jwt_secret_key" TEXT NULL,
    "created_at" TIMESTAMPTZ NOT NULL,
    "updated_at" TIMESTAMPTZ NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_tenants_name" ON "tenants" ("name");
CREATE UNIQUE INDEX IF NOT EXISTS "idx_tenants_prefix" ON "tenants" ("prefix");

CREATE TABLE IF NOT EXISTS "user_tenants" (
    "id" BIGSERIAL PRIMARY KEY,
    "user_id" BIGINT NOT NULL,
    "tenant_id" BIGINT NOT NULL,
    "created_at" TIMESTAMPTZ NOT NULL,
    "updated_at" TIMESTAMPTZ NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_user_tenant" ON "user_tenants" ("user_id", "tenant_id");

CREATE TABLE IF NOT EXISTS "users" (
    "id" BIGSERIAL PRIMARY KEY,
    "username" VARCHAR(50) NOT NULL,
    "password" TEXT NOT NULL,
    "role" VARCHAR(191) NOT NULL DEFAULT 'normal',
    "is_active" BOOLEAN NOT NULL DEFAULT TRUE,
    "created_at" TIMESTAMPTZ NOT NULL,
    "updated_at" TIMESTAMPTZ NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS "idx_users_username" ON "users" ("username");

CREATE TABLE IF NOT EXISTS "schema_migrations" (
    "version" VARCHAR(64) PRIMARY KEY,
    "description" VARCHAR(255) NOT NULL,
    "checksum" VARCHAR(64) NOT NULL,
    "applied_at" TIMESTAMPTZ NOT NULL
);

INSERT INTO "schema_migrations" ("version", "description", "checksum", "applied_at") VALUES
    (
        '20250101_0001_initial_unla_schema',
        'Create 8 Unla native tables (mcp_configs, mcp_config_versions, active_versions, users, tenants, user_tenants, sessions, messages), chat_settings, and indexes',
        '27c87e5d950212e1b8e677d9a5ccb7b5af2bd593d2642c0447089283b05b6b01',
        NOW()
    ),
    (
        '20250601_0002_prompts_and_chat_reasoning',
        'Add prompts column to mcp_configs/mcp_config_versions and reasoning_content column to messages',
        'fb82f0bfd08953909c32aa1f842cb586a1f1b1df9d03f713f9b808a09ad98f16',
        NOW()
    ),
    (
        '20261207_0003_tenant_jwt_secret_key',
        'Add jwt_secret_key column to tenants for per-tenant data-plane JWT verification',
        '93f5632fd5b677d12fc45c7ce9592b634924edd9c2424c0bf801190b44e3860b',
        NOW()
    )
ON CONFLICT ("version") DO NOTHING;
