-- Idempotent incremental PostgreSQL 13+ upgrade script for an existing AmoyLab/Unla database.
--
-- Safe to re-run multiple times. After applying this script, `bl-mcp-gateway` can be started
-- with `--skip-migrate` (or `SKIP_AUTO_MIGRATE=true` / `database.auto_migrate: false`) using a
-- least-privilege application DB role without DDL permissions.

-- Migration 20250101_0001_initial_unla_schema (supplementary table)
CREATE TABLE IF NOT EXISTS "chat_settings" (
    "k" VARCHAR(128) PRIMARY KEY,
    "v" TEXT NOT NULL
);

-- Migration 20250601_0002_prompts_and_chat_reasoning
ALTER TABLE "mcp_configs" ADD COLUMN IF NOT EXISTS "prompts" TEXT NULL;
ALTER TABLE "mcp_config_versions" ADD COLUMN IF NOT EXISTS "prompts" TEXT NULL;
ALTER TABLE "messages" ADD COLUMN IF NOT EXISTS "reasoning_content" TEXT NULL;

-- Migration 20261207_0003_tenant_jwt_secret_key
ALTER TABLE "tenants" ADD COLUMN IF NOT EXISTS "jwt_secret_key" TEXT NULL;

-- Record applied versions in schema_migrations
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
