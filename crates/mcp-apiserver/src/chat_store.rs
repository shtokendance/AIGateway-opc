use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use mcp_config::app::DatabaseConfig;
use mcp_store::migration::run_migrations_if_needed;
use sea_orm::entity::prelude::*;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectOptions, Database, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;

// ============================================================================
// SeaORM Entities — 1:1 aligned with Unla `sessions` & `messages` tables
// ============================================================================

pub mod session_entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "sessions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub created_at: Option<DateTimeUtc>,
        pub title: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod message_entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "messages")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub session_id: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub content: Option<String>,
        pub sender: Option<String>,
        pub timestamp: Option<DateTimeUtc>,
        #[sea_orm(column_type = "Text", nullable)]
        pub reasoning_content: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub tool_calls: Option<String>,
        #[sea_orm(column_type = "Text", nullable)]
        pub tool_result: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod chat_setting_entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "chat_settings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub k: String,
        #[sea_orm(column_type = "Text")]
        pub v: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

// ============================================================================
// Domain DTOs
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    #[serde(alias = "sessionId")]
    pub session_id: String,
    pub sender: String,
    pub role: String,
    pub content: String,
    pub timestamp: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    #[serde(rename = "toolCalls", default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<String>,
    #[serde(rename = "toolResult", default, skip_serializing_if = "Option::is_none")]
    pub tool_result: Option<String>,
}

fn parse_ts(raw: Option<&str>) -> DateTime<Utc> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

fn session_model_to_dto(m: session_entity::Model) -> ChatSession {
    ChatSession {
        id: m.id,
        title: m.title.unwrap_or_else(|| "New Chat".into()),
        created_at: m.created_at.unwrap_or_else(Utc::now).to_rfc3339(),
    }
}

fn message_model_to_dto(m: message_entity::Model) -> ChatMessage {
    let sender = m.sender.unwrap_or_else(|| "user".into());
    ChatMessage {
        id: m.id,
        session_id: m.session_id.unwrap_or_default(),
        role: sender.clone(),
        sender,
        content: m.content.unwrap_or_default(),
        timestamp: m.timestamp.unwrap_or_else(Utc::now).to_rfc3339(),
        reasoning_content: m.reasoning_content,
        tool_calls: m.tool_calls,
        tool_result: m.tool_result,
    }
}

// ============================================================================
// SeaORM DB Backend (`sessions`, `messages`, `chat_settings`)
// ============================================================================

#[derive(Clone)]
struct ChatDb {
    db: DatabaseConnection,
}

impl ChatDb {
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
            .map_err(|e| format!("chat db connect ({}): {e}", cfg.db_type))?;
        let this = Self { db };
        if cfg.should_auto_migrate() {
            run_migrations_if_needed(cfg, &this.db).await?;
        }
        Ok(this)
    }
}

// ============================================================================
// ChatStore (stateless direct DB via SeaORM, or in-memory fallback when no DB)
// ============================================================================

#[derive(Default)]
struct ChatInner {
    system_prompt: String,
    sessions: BTreeMap<String, ChatSession>,
    messages: BTreeMap<String, Vec<ChatMessage>>,
}

#[derive(Clone, Default)]
pub struct ChatStore {
    inner: Arc<RwLock<ChatInner>>,
    db: Option<ChatDb>,
}

impl ChatStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn connect(db_cfg: &DatabaseConfig) -> Result<Self, String> {
        let db = ChatDb::connect(db_cfg).await?;
        Ok(Self {
            inner: Arc::new(RwLock::new(ChatInner::default())),
            db: Some(db),
        })
    }

    pub async fn list_sessions(&self) -> Vec<ChatSession> {
        if let Some(db) = &self.db {
            return session_entity::Entity::find()
                .order_by_desc(session_entity::Column::CreatedAt)
                .all(&db.db)
                .await
                .map(|rows| rows.into_iter().map(session_model_to_dto).collect())
                .unwrap_or_default();
        }
        self.inner.read().await.sessions.values().cloned().collect()
    }

    pub async fn delete_session(&self, id: &str) {
        if let Some(db) = &self.db {
            if let Ok(txn) = db.db.begin().await {
                let _ = message_entity::Entity::delete_many()
                    .filter(message_entity::Column::SessionId.eq(id))
                    .exec(&txn)
                    .await;
                let _ = session_entity::Entity::delete_by_id(id.to_string())
                    .exec(&txn)
                    .await;
                let _ = txn.commit().await;
            }
            return;
        }
        let mut g = self.inner.write().await;
        g.sessions.remove(id);
        g.messages.remove(id);
    }

    pub async fn set_title(&self, id: &str, title: String) -> Option<ChatSession> {
        if let Some(db) = &self.db {
            let existing = session_entity::Entity::find_by_id(id.to_string())
                .one(&db.db)
                .await
                .ok()??;
            let mut am: session_entity::ActiveModel = existing.into();
            am.title = Set(Some(title));
            let updated = am.update(&db.db).await.ok()?;
            return Some(session_model_to_dto(updated));
        }
        let mut g = self.inner.write().await;
        let s = g.sessions.get_mut(id)?;
        s.title = title;
        Some(s.clone())
    }

    pub async fn get_messages(&self, session_id: &str) -> Vec<ChatMessage> {
        if let Some(db) = &self.db {
            return message_entity::Entity::find()
                .filter(message_entity::Column::SessionId.eq(session_id))
                .order_by_asc(message_entity::Column::Timestamp)
                .all(&db.db)
                .await
                .map(|rows| rows.into_iter().map(message_model_to_dto).collect())
                .unwrap_or_default();
        }
        self.inner
            .read()
            .await
            .messages
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "mirrors the full chat message persistence schema"
    )]
    pub async fn append_message_full(
        &self,
        id: Option<String>,
        session_id: Option<String>,
        sender: String,
        content: String,
        timestamp: Option<String>,
        reasoning_content: Option<String>,
        tool_calls: Option<String>,
        tool_result: Option<String>,
    ) -> ChatMessage {
        let sid = session_id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let mid = id
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let ts_dt = parse_ts(timestamp.as_deref().filter(|s| !s.is_empty()));
        let ts_str = ts_dt.to_rfc3339();

        let msg = ChatMessage {
            id: mid.clone(),
            session_id: sid.clone(),
            sender: sender.clone(),
            role: sender.clone(),
            content: content.clone(),
            timestamp: ts_str.clone(),
            reasoning_content: reasoning_content.clone(),
            tool_calls: tool_calls.clone(),
            tool_result: tool_result.clone(),
        };

        if let Some(db) = &self.db {
            if let Ok(txn) = db.db.begin().await {
                if session_entity::Entity::find_by_id(sid.clone())
                    .one(&txn)
                    .await
                    .ok()
                    .flatten()
                    .is_none()
                {
                    let s_am = session_entity::ActiveModel {
                        id: Set(sid.clone()),
                        created_at: Set(Some(ts_dt)),
                        title: Set(Some("New Chat".into())),
                    };
                    let _ = s_am.insert(&txn).await;
                }

                if let Ok(Some(existing)) = message_entity::Entity::find_by_id(mid.clone()).one(&txn).await {
                    let mut m_am: message_entity::ActiveModel = existing.into();
                    m_am.content = Set(Some(content));
                    m_am.sender = Set(Some(sender));
                    m_am.timestamp = Set(Some(ts_dt));
                    m_am.reasoning_content = Set(reasoning_content);
                    m_am.tool_calls = Set(tool_calls);
                    m_am.tool_result = Set(tool_result);
                    let _ = m_am.update(&txn).await;
                } else {
                    let m_am = message_entity::ActiveModel {
                        id: Set(mid),
                        session_id: Set(Some(sid)),
                        content: Set(Some(content)),
                        sender: Set(Some(sender)),
                        timestamp: Set(Some(ts_dt)),
                        reasoning_content: Set(reasoning_content),
                        tool_calls: Set(tool_calls),
                        tool_result: Set(tool_result),
                    };
                    let _ = m_am.insert(&txn).await;
                }
                let _ = txn.commit().await;
            }
            return msg;
        }

        let mut g = self.inner.write().await;
        g.sessions.entry(sid.clone()).or_insert_with(|| ChatSession {
            id: sid.clone(),
            title: "New Chat".into(),
            created_at: ts_str,
        });
        g.messages.entry(sid).or_default().push(msg.clone());
        msg
    }

    pub async fn append_message(
        &self,
        session_id: Option<String>,
        role: String,
        content: String,
    ) -> ChatMessage {
        self.append_message_full(None, session_id, role, content, None, None, None, None)
            .await
    }

    pub async fn get_system_prompt(&self) -> String {
        if let Some(db) = &self.db {
            return chat_setting_entity::Entity::find_by_id("system_prompt".to_string())
                .one(&db.db)
                .await
                .ok()
                .flatten()
                .map(|m| m.v)
                .unwrap_or_default();
        }
        self.inner.read().await.system_prompt.clone()
    }

    pub async fn set_system_prompt(&self, prompt: String) {
        if let Some(db) = &self.db {
            if let Ok(Some(existing)) = chat_setting_entity::Entity::find_by_id("system_prompt".to_string())
                .one(&db.db)
                .await
            {
                let mut am: chat_setting_entity::ActiveModel = existing.into();
                am.v = Set(prompt);
                let _ = am.update(&db.db).await;
            } else {
                let am = chat_setting_entity::ActiveModel {
                    k: Set("system_prompt".into()),
                    v: Set(prompt),
                };
                let _ = am.insert(&db.db).await;
            }
            return;
        }
        self.inner.write().await.system_prompt = prompt;
    }
}
