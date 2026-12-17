use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use mcp_config::app::RedisCommonConfig;
use mcp_store::redis_client::UniversalRedis;
use mcp_template::context::RequestWrapper;
use serde::{Deserialize, Serialize};
use tokio::sync::{RwLock, broadcast, watch};
use uuid::Uuid;

pub type SessionFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Default idle TTL for local in-memory sessions (5 minutes), overridable via env.
const DEFAULT_LOCAL_SESSION_IDLE_TTL_SECS: u64 = 300;

fn local_session_idle_ttl_secs() -> u64 {
    std::env::var("MCP_SESSION_IDLE_TTL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(DEFAULT_LOCAL_SESSION_IDLE_TTL_SECS)
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SseEvent {
    pub id: u64,
    pub event: String,
    pub data: String,
}

/// Persisted session metadata 1:1 wire-compatible with `unla/internal/mcp/session/session.go:Meta`
/// (`{ id, created_at, prefix, type, request: {headers, query, cookies}, extra }`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedSession {
    #[serde(default)]
    pub id: String,
    #[serde(default = "now_rfc3339")]
    pub created_at: String,
    pub prefix: String,
    #[serde(rename = "type", default = "default_session_type")]
    pub session_type: String,
    #[serde(rename = "request", alias = "request_info", default)]
    pub request_info: RequestWrapper,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<String>,
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339()
}

fn default_session_type() -> String {
    "sse".to_string()
}

/// Wire format for Redis Streams session bus 1:1 compatible with `unla/internal/mcp/session/redis.go:121-186`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnlaStreamMeta {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(rename = "type", default, skip_serializing_if = "String::is_empty")]
    pub session_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestWrapper>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnlaStreamMessage {
    #[serde(rename = "Event", alias = "event")]
    pub event: String,
    /// Go `encoding/json` encodes `[]byte` as standard base64 string.
    #[serde(rename = "Data", alias = "data")]
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UnlaStreamEnvelope {
    pub action: String, // "create", "update", "delete", "event"
    #[serde(default)]
    pub meta: Option<UnlaStreamMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<UnlaStreamMessage>,
    /// Optional origin node ID ignored by Go Unla's `encoding/json`, used by Rust nodes to skip self-echo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub origin_node: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SessionBusAction {
    Event { event: String, data: String },
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionBusMessage {
    pub origin_node: String,
    pub session_id: String,
    #[serde(flatten)]
    pub action: SessionBusAction,
}

/// Serializes a `SessionBusMessage` into Unla's exact Redis Stream JSON wire format
/// (`{ action, meta: { id }, message: { Event, Data: <base64> } }`).
pub fn encode_unla_session_stream_event(msg: &SessionBusMessage) -> String {
    let env = match &msg.action {
        SessionBusAction::Event { event, data } => UnlaStreamEnvelope {
            action: "event".into(),
            meta: Some(UnlaStreamMeta {
                id: msg.session_id.clone(),
                created_at: String::new(),
                prefix: String::new(),
                session_type: String::new(),
                request: None,
            }),
            message: Some(UnlaStreamMessage {
                event: event.clone(),
                data: STANDARD.encode(data.as_bytes()),
            }),
            origin_node: msg.origin_node.clone(),
        },
        SessionBusAction::Delete => UnlaStreamEnvelope {
            action: "delete".into(),
            meta: Some(UnlaStreamMeta {
                id: msg.session_id.clone(),
                created_at: String::new(),
                prefix: String::new(),
                session_type: String::new(),
                request: None,
            }),
            message: None,
            origin_node: msg.origin_node.clone(),
        },
    };
    serde_json::to_string(&env).unwrap_or_default()
}

/// Decodes either Unla's native Redis Stream envelope (`{ action, meta, message: { Event, Data } }`)
/// or legacy Rust `SessionBusMessage`.
pub fn decode_unla_session_stream_event(raw: &str) -> Option<SessionBusMessage> {
    if let Ok(env) = serde_json::from_str::<UnlaStreamEnvelope>(raw)
        && let Some(meta) = env.meta
    {
        match env.action.as_str() {
            "event" => {
                let m = env.message?;
                let decoded_data = STANDARD
                    .decode(m.data.as_bytes())
                    .ok()
                    .and_then(|b| String::from_utf8(b).ok())
                    .unwrap_or(m.data);
                return Some(SessionBusMessage {
                    origin_node: env.origin_node,
                    session_id: meta.id,
                    action: SessionBusAction::Event {
                        event: m.event,
                        data: decoded_data,
                    },
                });
            }
            "delete" => {
                return Some(SessionBusMessage {
                    origin_node: env.origin_node,
                    session_id: meta.id,
                    action: SessionBusAction::Delete,
                });
            }
            _ => return None,
        }
    }
    serde_json::from_str::<SessionBusMessage>(raw).ok()
}

/// Pluggable cluster session storage + event bus for multi-replica SSE routing
/// (production `RedisClusterBackend` + deterministic `InProcessClusterBackend` for tests).
pub trait ClusterSessionBackend: Send + Sync {
    fn save_session<'a>(
        &'a self,
        id: &'a str,
        data: &'a PersistedSession,
    ) -> SessionFuture<'a, Result<(), String>>;
    fn load_session<'a>(&'a self, id: &'a str)
    -> SessionFuture<'a, Result<Option<PersistedSession>, String>>;
    fn touch_session<'a>(&'a self, id: &'a str) -> SessionFuture<'a, Result<(), String>>;
    fn delete_session<'a>(&'a self, id: &'a str) -> SessionFuture<'a, Result<bool, String>>;
    fn publish<'a>(&'a self, msg: &'a SessionBusMessage) -> SessionFuture<'a, Result<(), String>>;
    fn subscribe(&self) -> broadcast::Receiver<SessionBusMessage>;
    fn ping(&self) -> SessionFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

/// In-process shared cluster backend simulating Redis across multiple gateway instances in tests.
#[derive(Clone)]
pub struct InProcessClusterBackend {
    records: Arc<RwLock<HashMap<String, PersistedSession>>>,
    bus: broadcast::Sender<SessionBusMessage>,
}

impl Default for InProcessClusterBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl InProcessClusterBackend {
    pub fn new() -> Self {
        let (bus, _) = broadcast::channel(256);
        Self {
            records: Arc::new(RwLock::new(HashMap::new())),
            bus,
        }
    }
}

impl ClusterSessionBackend for InProcessClusterBackend {
    fn save_session<'a>(
        &'a self,
        id: &'a str,
        data: &'a PersistedSession,
    ) -> SessionFuture<'a, Result<(), String>> {
        let id = id.to_string();
        let data = data.clone();
        Box::pin(async move {
            self.records.write().await.insert(id, data);
            Ok(())
        })
    }

    fn load_session<'a>(
        &'a self,
        id: &'a str,
    ) -> SessionFuture<'a, Result<Option<PersistedSession>, String>> {
        let id = id.to_string();
        Box::pin(async move { Ok(self.records.read().await.get(&id).cloned()) })
    }

    fn touch_session<'a>(&'a self, _id: &'a str) -> SessionFuture<'a, Result<(), String>> {
        Box::pin(async move { Ok(()) })
    }

    fn delete_session<'a>(&'a self, id: &'a str) -> SessionFuture<'a, Result<bool, String>> {
        let id = id.to_string();
        Box::pin(async move { Ok(self.records.write().await.remove(&id).is_some()) })
    }

    fn publish<'a>(&'a self, msg: &'a SessionBusMessage) -> SessionFuture<'a, Result<(), String>> {
        let msg = msg.clone();
        Box::pin(async move {
            if let Err(err) = self.bus.send(msg) {
                tracing::trace!(error = %err, "no active session-bus subscribers");
            }
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<SessionBusMessage> {
        self.bus.subscribe()
    }
}

/// Redis-backed cluster session backend supporting `single`, `cluster`, and `sentinel`
/// using `{prefix}:{id}` + `{prefix}:ids` key schema and Redis Streams (`XADD`/`XREAD`)
/// on `topic` for cross-instance SSE event & close delivery (aligned with `unla/internal/mcp/session/redis.go`).
pub struct RedisClusterBackend {
    redis: UniversalRedis,
    prefix: String,
    topic: String,
    ttl_secs: u64,
    bus: broadcast::Sender<SessionBusMessage>,
}

impl RedisClusterBackend {
    pub fn from_config(cfg: &RedisCommonConfig, ttl_secs: u64) -> Result<Self, String> {
        let redis = UniversalRedis::from_config(cfg)?;
        Ok(Self::with_client(
            redis,
            cfg.prefix.clone(),
            cfg.topic.clone(),
            ttl_secs,
        ))
    }

    pub fn new(
        redis_url: &str,
        prefix: impl Into<String>,
        topic: impl Into<String>,
        ttl_secs: u64,
    ) -> Result<Self, String> {
        let redis = UniversalRedis::from_url(redis_url)?;
        Ok(Self::with_client(redis, prefix, topic, ttl_secs))
    }

    fn with_client(
        redis: UniversalRedis,
        prefix: impl Into<String>,
        topic: impl Into<String>,
        ttl_secs: u64,
    ) -> Self {
        let prefix = prefix.into();
        let prefix = if prefix.trim().is_empty() {
            "session".to_string()
        } else {
            prefix.trim_end_matches(':').to_string()
        };
        let topic = topic.into();
        let topic = if topic.trim().is_empty() {
            "mcp-gateway:session".to_string()
        } else {
            topic
        };
        let ttl_secs = if ttl_secs == 0 { 86_400 } else { ttl_secs };
        let (bus, _) = broadcast::channel(512);

        // Background Redis Streams reader (`XREAD BLOCK 10000 STREAMS <topic> $`) reusing one
        // persistent connection across Single, Cluster, and Sentinel topologies identically to Unla.
        let mut reader = redis.stream_reader();
        let topic_bg = topic.clone();
        let bus_bg = bus.clone();
        tokio::spawn(async move {
            let mut last_id = "$".to_string();
            loop {
                match reader.xread_block(&topic_bg, &last_id, 10_000).await {
                    Ok(entries) => {
                        for (msg_id, fields) in entries {
                            last_id = msg_id;
                            if let Some(payload) = fields.get("config")
                                && let Some(parsed) = decode_unla_session_stream_event(payload)
                                && let Err(err) = bus_bg.send(parsed)
                            {
                                tracing::trace!(error = %err, "no active redis session-bus subscribers");
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!(topic = %topic_bg, error = %e, "redis session stream xread failed");
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    }
                }
            }
        });

        Self {
            redis,
            prefix,
            topic,
            ttl_secs,
            bus,
        }
    }

    fn session_key(&self, id: &str) -> String {
        format!("{}:{id}", self.prefix)
    }

    fn ids_key(&self) -> String {
        format!("{}:ids", self.prefix)
    }
}

impl ClusterSessionBackend for RedisClusterBackend {
    fn save_session<'a>(
        &'a self,
        id: &'a str,
        data: &'a PersistedSession,
    ) -> SessionFuture<'a, Result<(), String>> {
        let key = self.session_key(id);
        let ids_key = self.ids_key();
        let topic = self.topic.clone();
        let id = id.to_string();
        let payload = serde_json::to_string(data).unwrap_or_else(|_| data.prefix.clone());
        let create_env = serde_json::to_string(&UnlaStreamEnvelope {
            action: "create".into(),
            meta: Some(UnlaStreamMeta {
                id: id.clone(),
                created_at: data.created_at.clone(),
                prefix: data.prefix.clone(),
                session_type: data.session_type.clone(),
                request: Some(data.request_info.clone()),
            }),
            message: None,
            origin_node: String::new(),
        })
        .unwrap_or_default();
        let ttl = self.ttl_secs;
        Box::pin(async move {
            let ts = Utc::now().timestamp().to_string();
            let set_fut = self.redis.set_string(&key, &payload, Some(ttl));
            let idx_fut = async {
                self.redis.sadd(&ids_key, &id).await?;
                self.redis.expire(&ids_key, ttl).await
            };
            let fields = [("config", create_env.as_str()), ("timestamp", ts.as_str())];
            let xadd_fut = self.redis.xadd_maxlen(&topic, 128, &fields);
            let (set_res, idx_res, _) = tokio::join!(set_fut, idx_fut, xadd_fut);
            set_res?;
            idx_res?;
            Ok(())
        })
    }

    fn load_session<'a>(
        &'a self,
        id: &'a str,
    ) -> SessionFuture<'a, Result<Option<PersistedSession>, String>> {
        let key = self.session_key(id);
        let ids_key = self.ids_key();
        let id = id.to_string();
        let ttl = self.ttl_secs;
        Box::pin(async move {
            let Some(raw) = self.redis.get_string(&key).await? else {
                return Ok(None);
            };
            let (_, _) = tokio::join!(self.redis.expire(&key, ttl), self.redis.expire(&ids_key, ttl));
            let parsed = serde_json::from_str::<PersistedSession>(&raw).unwrap_or(PersistedSession {
                id,
                created_at: now_rfc3339(),
                prefix: raw,
                session_type: default_session_type(),
                request_info: RequestWrapper::default(),
                extra: None,
            });
            Ok(Some(parsed))
        })
    }

    fn touch_session<'a>(&'a self, id: &'a str) -> SessionFuture<'a, Result<(), String>> {
        let key = self.session_key(id);
        let ids_key = self.ids_key();
        let ttl = self.ttl_secs;
        Box::pin(async move {
            let (_, _) = tokio::join!(self.redis.expire(&key, ttl), self.redis.expire(&ids_key, ttl));
            Ok(())
        })
    }

    fn delete_session<'a>(&'a self, id: &'a str) -> SessionFuture<'a, Result<bool, String>> {
        let key = self.session_key(id);
        let ids_key = self.ids_key();
        let id = id.to_string();
        Box::pin(async move {
            let (del_res, _) = tokio::join!(self.redis.del(&key), self.redis.srem(&ids_key, &id));
            let del_n = del_res?;
            Ok(del_n > 0)
        })
    }

    fn publish<'a>(&'a self, msg: &'a SessionBusMessage) -> SessionFuture<'a, Result<(), String>> {
        let topic = self.topic.clone();
        let payload = encode_unla_session_stream_event(msg);
        Box::pin(async move {
            let ts = Utc::now().timestamp().to_string();
            let _ = self
                .redis
                .xadd_maxlen(&topic, 128, &[("config", &payload), ("timestamp", &ts)])
                .await?;
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<SessionBusMessage> {
        self.bus.subscribe()
    }

    fn ping(&self) -> SessionFuture<'_, Result<(), String>> {
        Box::pin(async move { self.redis.ping().await })
    }
}

#[derive(Clone)]
pub struct SessionHandle {
    pub id: String,
    pub prefix: String,
    request_info: Arc<RwLock<RequestWrapper>>,
    tx: Option<broadcast::Sender<SseEvent>>,
    closed_tx: Option<watch::Sender<bool>>,
    history: Arc<RwLock<VecDeque<SseEvent>>>,
    next_id: Arc<AtomicU64>,
    last_active: Arc<AtomicU64>,
    node_id: String,
    cluster: Option<Arc<dyn ClusterSessionBackend>>,
}

impl SessionHandle {
    fn touch(&self) {
        self.last_active.store(now_unix_secs(), Ordering::Relaxed);
    }

    fn is_idle_expired(&self, ttl_secs: u64) -> bool {
        now_unix_secs().saturating_sub(self.last_active.load(Ordering::Relaxed)) > ttl_secs
    }

    async fn push_local_event(&self, event: String, data: String) -> u64 {
        self.touch();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let ev = SseEvent { id, event, data };
        {
            let mut h = self.history.write().await;
            if h.len() >= 128 {
                h.pop_front();
            }
            h.push_back(ev.clone());
        }
        if let Some(tx) = &self.tx
            && let Err(err) = tx.send(ev)
        {
            tracing::trace!(error = %err, "no active SSE subscribers for session event");
        }
        id
    }

    pub fn subscribe_live(&self) -> Option<(broadcast::Receiver<SseEvent>, watch::Receiver<bool>)> {
        let tx = self.tx.as_ref()?;
        let closed_tx = self.closed_tx.as_ref()?;
        Some((tx.subscribe(), closed_tx.subscribe()))
    }

    pub(crate) fn close_local(&self) {
        if let Some(closed) = &self.closed_tx
            && let Err(err) = closed.send(true)
        {
            tracing::trace!(error = %err, "no active session-close watchers");
        }
    }

    pub async fn send_event(&self, event: impl Into<String>, data: impl Into<String>) -> u64 {
        let event = event.into();
        let data = data.into();

        if self.tx.is_some() {
            let id = self.push_local_event(event, data).await;
            if let Some(cluster) = &self.cluster {
                let _ = cluster.touch_session(&self.id).await;
            }
            return id;
        }

        // Remote proxy handle: publish event across cluster bus to the pod owning the SSE socket
        if let Some(cluster) = &self.cluster {
            let _ = cluster.touch_session(&self.id).await;
            let msg = SessionBusMessage {
                origin_node: self.node_id.clone(),
                session_id: self.id.clone(),
                action: SessionBusAction::Event { event, data },
            };
            if let Err(e) = cluster.publish(&msg).await {
                tracing::warn!(session_id = %self.id, error = %e, "failed publishing cross-node sse event");
            }
        }
        0
    }

    pub async fn events_since(&self, last_event_id: u64) -> Vec<SseEvent> {
        let h = self.history.read().await;
        h.iter().filter(|e| e.id > last_event_id).cloned().collect()
    }

    pub async fn request_info(&self) -> RequestWrapper {
        self.request_info.read().await.clone()
    }

    pub async fn set_request_info(&self, info: RequestWrapper) {
        *self.request_info.write().await = info;
    }
}

#[derive(Clone)]
pub struct SessionStore {
    node_id: String,
    sessions: Arc<RwLock<HashMap<String, SessionHandle>>>,
    cluster: Option<Arc<dyn ClusterSessionBackend>>,
}

impl Default for SessionStore {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionStore {
    pub fn new() -> Self {
        let sessions: Arc<RwLock<HashMap<String, SessionHandle>>> = Arc::new(RwLock::new(HashMap::new()));
        spawn_idle_reaper(sessions.clone());
        Self {
            node_id: Uuid::new_v4().to_string(),
            sessions,
            cluster: None,
        }
    }

    pub fn with_cluster_backend(backend: Arc<dyn ClusterSessionBackend>) -> Self {
        let node_id = Uuid::new_v4().to_string();
        let sessions: Arc<RwLock<HashMap<String, SessionHandle>>> = Arc::new(RwLock::new(HashMap::new()));

        let mut rx = backend.subscribe();
        let node_bg = node_id.clone();
        let sessions_bg = sessions.clone();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(msg) => {
                        if msg.origin_node == node_bg {
                            continue;
                        }
                        match msg.action {
                            SessionBusAction::Event { event, data } => {
                                let target = sessions_bg.read().await.get(&msg.session_id).cloned();
                                if let Some(handle) = target {
                                    handle.push_local_event(event, data).await;
                                }
                            }
                            SessionBusAction::Delete => {
                                if let Some(handle) = sessions_bg.write().await.remove(&msg.session_id) {
                                    handle.close_local();
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        tracing::warn!(skipped, "cluster session event receiver lagged");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });

        spawn_idle_reaper(sessions.clone());
        Self {
            node_id,
            sessions,
            cluster: Some(backend),
        }
    }

    pub fn with_redis_config(cfg: &RedisCommonConfig, ttl_secs: u64) -> Result<Self, String> {
        let backend = Arc::new(RedisClusterBackend::from_config(cfg, ttl_secs)?);
        Ok(Self::with_cluster_backend(backend))
    }

    pub fn with_redis(redis_url: &str, prefix: impl Into<String>, ttl_secs: u64) -> Result<Self, String> {
        Self::with_redis_topic(redis_url, prefix, "", ttl_secs)
    }

    pub fn with_redis_topic(
        redis_url: &str,
        prefix: impl Into<String>,
        topic: impl Into<String>,
        ttl_secs: u64,
    ) -> Result<Self, String> {
        let backend = RedisClusterBackend::new(redis_url, prefix, topic, ttl_secs)?;
        Ok(Self::with_cluster_backend(Arc::new(backend)))
    }

    pub async fn ping_backend(&self) -> Result<(), String> {
        if let Some(cluster) = &self.cluster {
            cluster.ping().await?;
        }
        Ok(())
    }

    pub async fn create(
        &self,
        prefix: &str,
    ) -> (
        SessionHandle,
        broadcast::Receiver<SseEvent>,
        watch::Receiver<bool>,
    ) {
        self.create_with_request(prefix, RequestWrapper::default()).await
    }

    pub async fn create_with_request(
        &self,
        prefix: &str,
        request_info: RequestWrapper,
    ) -> (
        SessionHandle,
        broadcast::Receiver<SseEvent>,
        watch::Receiver<bool>,
    ) {
        self.create_with_type(prefix, "sse", request_info).await
    }

    pub async fn create_with_type(
        &self,
        prefix: &str,
        session_type: &str,
        request_info: RequestWrapper,
    ) -> (
        SessionHandle,
        broadcast::Receiver<SseEvent>,
        watch::Receiver<bool>,
    ) {
        let id = Uuid::new_v4().to_string();
        let (tx, rx) = broadcast::channel(128);
        let (closed_tx, closed_rx) = watch::channel(false);
        let handle = SessionHandle {
            id: id.clone(),
            prefix: prefix.to_string(),
            request_info: Arc::new(RwLock::new(request_info.clone())),
            tx: Some(tx),
            closed_tx: Some(closed_tx),
            history: Arc::new(RwLock::new(VecDeque::with_capacity(32))),
            next_id: Arc::new(AtomicU64::new(0)),
            last_active: Arc::new(AtomicU64::new(now_unix_secs())),
            node_id: self.node_id.clone(),
            cluster: self.cluster.clone(),
        };
        self.sessions.write().await.insert(id.clone(), handle.clone());

        if let Some(cluster) = &self.cluster {
            let persisted = PersistedSession {
                id: id.clone(),
                created_at: now_rfc3339(),
                prefix: prefix.to_string(),
                session_type: session_type.to_string(),
                request_info,
                extra: None,
            };
            if let Err(e) = cluster.save_session(&id, &persisted).await {
                tracing::warn!(session_id = %id, error = %e, "failed persisting session to cluster backend");
            }
        }
        (handle, rx, closed_rx)
    }

    pub async fn get(&self, id: &str) -> Option<SessionHandle> {
        if let Some(local) = self.sessions.read().await.get(id).cloned() {
            local.touch();
            return Some(local);
        }
        if let Some(cluster) = &self.cluster
            && let Ok(Some(persisted)) = cluster.load_session(id).await
        {
            // Return a remote proxy handle without inserting into local `sessions`
            // so `send_event` publishes across the cluster bus to the owning pod.
            return Some(SessionHandle {
                id: id.to_string(),
                prefix: persisted.prefix,
                request_info: Arc::new(RwLock::new(persisted.request_info)),
                tx: None,
                closed_tx: None,
                history: Arc::new(RwLock::new(VecDeque::new())),
                next_id: Arc::new(AtomicU64::new(0)),
                last_active: Arc::new(AtomicU64::new(now_unix_secs())),
                node_id: self.node_id.clone(),
                cluster: Some(cluster.clone()),
            });
        }
        None
    }

    pub async fn remove(&self, id: &str) -> bool {
        let removed_local = if let Some(handle) = self.sessions.write().await.remove(id) {
            handle.close_local();
            true
        } else {
            false
        };
        let mut removed_cluster = false;
        if let Some(cluster) = &self.cluster {
            if let Ok(deleted) = cluster.delete_session(id).await {
                removed_cluster = deleted;
            }
            let msg = SessionBusMessage {
                origin_node: self.node_id.clone(),
                session_id: id.to_string(),
                action: SessionBusAction::Delete,
            };
            let _ = cluster.publish(&msg).await;
        }
        removed_local || removed_cluster
    }
}

fn spawn_idle_reaper(sessions: Arc<RwLock<HashMap<String, SessionHandle>>>) {
    let ttl_secs = local_session_idle_ttl_secs();
    let check_interval = Duration::from_secs((ttl_secs / 6).clamp(5, 60));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(check_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let expired: Vec<(String, SessionHandle)> = {
                let mut map = sessions.write().await;
                let expired_ids: Vec<String> = map
                    .iter()
                    .filter(|(_, h)| h.is_idle_expired(ttl_secs))
                    .map(|(id, _)| id.clone())
                    .collect();
                expired_ids
                    .into_iter()
                    .filter_map(|id| map.remove(&id).map(|h| (id, h)))
                    .collect()
            };
            let count = expired.len();
            for (_, handle) in expired {
                handle.close_local();
            }
            if count > 0 {
                tracing::debug!(count, ttl_secs, "reaped idle local MCP sessions");
            }
        }
    });
}
