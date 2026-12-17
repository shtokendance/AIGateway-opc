use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use chrono::Utc;
use mcp_config::app::{NotifierConfig, RedisCommonConfig};
use mcp_config::mcp::MCPConfig;
use tokio::sync::broadcast;

use crate::error::StoreError;
use crate::redis_client::UniversalRedis;

pub type NotifyFuture<'a> = Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>>;

/// Broadcasts a local reload tick; having zero active subscribers is benign at startup/shutdown.
fn publish_local(tx: &broadcast::Sender<()>) {
    if let Err(err) = tx.send(()) {
        tracing::trace!(error = %err, "no active local reload subscribers");
    }
}

pub trait ReloadNotifier: Send + Sync {
    fn notify_reload(&self) -> NotifyFuture<'_>;
    /// Sends a typed config update matching `unla`'s `Notifier.NotifyUpdate(ctx, cfg)`:
    /// `Some(cfg)` publishes the changed `MCPConfig` JSON; `None` publishes `"null"` for full reload.
    fn notify_update<'a>(&'a self, _cfg: Option<&'a MCPConfig>) -> NotifyFuture<'a> {
        self.notify_reload()
    }
    /// Verifies remote notifier connectivity at startup (fail-fast `PING` for Redis).
    fn check_connection(&self) -> NotifyFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn subscribe(&self) -> broadcast::Receiver<()>;
    fn trigger_local(&self);
}

#[derive(Clone)]
pub struct LocalNotifier {
    tx: broadcast::Sender<()>,
}

impl Default for LocalNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalNotifier {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(32);
        Self { tx }
    }
}

impl ReloadNotifier for LocalNotifier {
    fn notify_reload(&self) -> NotifyFuture<'_> {
        Box::pin(async move {
            publish_local(&self.tx);
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    fn trigger_local(&self) {
        publish_local(&self.tx);
    }
}

/// Signal-based reload notifier (`SIGHUP` on Unix).
pub struct SignalNotifier {
    pid_file: PathBuf,
    tx: broadcast::Sender<()>,
}

impl SignalNotifier {
    pub fn new(pid_file: impl Into<PathBuf>, listen: bool) -> Self {
        let (tx, _) = broadcast::channel(32);
        #[cfg(unix)]
        if listen {
            let tx_bg = tx.clone();
            tokio::spawn(async move {
                use tokio::signal::unix::{SignalKind, signal};
                if let Ok(mut sig) = signal(SignalKind::hangup()) {
                    while sig.recv().await.is_some() {
                        publish_local(&tx_bg);
                    }
                }
            });
        }
        Self {
            pid_file: pid_file.into(),
            tx,
        }
    }
}

impl ReloadNotifier for SignalNotifier {
    fn notify_reload(&self) -> NotifyFuture<'_> {
        Box::pin(async move {
            let raw = tokio::fs::read_to_string(&self.pid_file).await.map_err(|e| {
                StoreError::Internal(format!("read pid file '{}': {e}", self.pid_file.display()))
            })?;
            let pid: u32 = raw
                .trim()
                .parse()
                .map_err(|_| StoreError::Internal(format!("invalid pid in '{}'", self.pid_file.display())))?;
            let status = tokio::process::Command::new("kill")
                .args(["-HUP", &pid.to_string()])
                .status()
                .await
                .map_err(|e| StoreError::Internal(format!("send SIGHUP: {e}")))?;
            if !status.success() {
                return Err(StoreError::Internal(format!(
                    "kill -HUP {pid} exited with {status}"
                )));
            }
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    fn trigger_local(&self) {
        publish_local(&self.tx);
    }
}

/// HTTP API-based reload notifier (`POST /_reload`).
pub struct ApiNotifier {
    client: reqwest::Client,
    target_url: String,
    tx: broadcast::Sender<()>,
}

impl ApiNotifier {
    pub fn new(target_url: impl Into<String>) -> Self {
        let (tx, _) = broadcast::channel(32);
        Self {
            client: reqwest::Client::new(),
            target_url: target_url.into(),
            tx,
        }
    }
}

impl ReloadNotifier for ApiNotifier {
    fn notify_reload(&self) -> NotifyFuture<'_> {
        Box::pin(async move {
            if self.target_url.is_empty() {
                publish_local(&self.tx);
                return Ok(());
            }
            let resp = self
                .client
                .post(&self.target_url)
                .send()
                .await
                .map_err(|e| StoreError::Internal(format!("api notifier post: {e}")))?;
            if !resp.status().is_success() {
                return Err(StoreError::Internal(format!(
                    "api notifier status {}",
                    resp.status()
                )));
            }
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    fn trigger_local(&self) {
        publish_local(&self.tx);
    }
}

/// Redis Streams reload notifier supporting `single`, `cluster`, and `sentinel`
/// (1:1 wire-compatible with `unla/internal/mcp/storage/notifier/redis.go`).
pub struct RedisNotifier {
    redis: UniversalRedis,
    stream_name: String,
    tx: broadcast::Sender<()>,
}

impl RedisNotifier {
    pub fn from_config(
        cfg: &RedisCommonConfig,
        stream_name: impl Into<String>,
        listen: bool,
    ) -> Result<Self, StoreError> {
        let redis = UniversalRedis::from_config(cfg).map_err(StoreError::Internal)?;
        Ok(Self::with_client(redis, stream_name, listen))
    }

    pub fn new(redis_url: &str, stream_name: impl Into<String>, listen: bool) -> Result<Self, StoreError> {
        let redis = UniversalRedis::from_url(redis_url).map_err(StoreError::Internal)?;
        Ok(Self::with_client(redis, stream_name, listen))
    }

    fn with_client(redis: UniversalRedis, stream_name: impl Into<String>, listen: bool) -> Self {
        let stream_name = stream_name.into();
        let (tx, _) = broadcast::channel(32);

        if listen {
            let mut reader = redis.stream_reader();
            let stream_bg = stream_name.clone();
            let tx_bg = tx.clone();
            tokio::spawn(async move {
                let mut last_id = "$".to_string();
                loop {
                    match reader.xread_block(&stream_bg, &last_id, 10_000).await {
                        Ok(entries) => {
                            for (msg_id, _fields) in entries {
                                last_id = msg_id;
                                publish_local(&tx_bg);
                            }
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, stream = %stream_bg, "redis notifier xread failed");
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        }
                    }
                }
            });
        }

        Self {
            redis,
            stream_name,
            tx,
        }
    }
}

impl ReloadNotifier for RedisNotifier {
    fn notify_reload(&self) -> NotifyFuture<'_> {
        self.notify_update(None)
    }

    fn notify_update<'a>(&'a self, cfg: Option<&'a MCPConfig>) -> NotifyFuture<'a> {
        Box::pin(async move {
            // Match `unla/internal/mcp/storage/notifier/redis.go:130-144`:
            // `json.Marshal(server)` emits full MCPConfig JSON or `"null"` when `server == nil`.
            let payload = match cfg {
                Some(c) => serde_json::to_string(c).map_err(|e| StoreError::Internal(e.to_string()))?,
                None => "null".to_string(),
            };
            let ts = Utc::now().timestamp().to_string();
            self.redis
                .xadd_maxlen(&self.stream_name, 1, &[("config", &payload), ("timestamp", &ts)])
                .await
                .map_err(StoreError::Internal)?;
            Ok(())
        })
    }

    fn check_connection(&self) -> NotifyFuture<'_> {
        Box::pin(async move { self.redis.ping().await.map_err(StoreError::Internal) })
    }

    fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    fn trigger_local(&self) {
        publish_local(&self.tx);
    }
}

/// Composite notifier fanning out to multiple child notifiers.
pub struct CompositeNotifier {
    children: Vec<Arc<dyn ReloadNotifier>>,
    tx: broadcast::Sender<()>,
}

impl CompositeNotifier {
    pub fn new(children: Vec<Arc<dyn ReloadNotifier>>) -> Self {
        let (tx, _) = broadcast::channel(32);
        for child in &children {
            let mut rx = child.subscribe();
            let tx_bg = tx.clone();
            tokio::spawn(async move {
                while rx.recv().await.is_ok() {
                    publish_local(&tx_bg);
                }
            });
        }
        Self { children, tx }
    }
}

impl ReloadNotifier for CompositeNotifier {
    fn notify_reload(&self) -> NotifyFuture<'_> {
        Box::pin(async move {
            for c in &self.children {
                c.notify_reload().await?;
            }
            Ok(())
        })
    }

    fn notify_update<'a>(&'a self, cfg: Option<&'a MCPConfig>) -> NotifyFuture<'a> {
        Box::pin(async move {
            for c in &self.children {
                c.notify_update(cfg).await?;
            }
            Ok(())
        })
    }

    fn check_connection(&self) -> NotifyFuture<'_> {
        Box::pin(async move {
            for c in &self.children {
                c.check_connection().await?;
            }
            Ok(())
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<()> {
        self.tx.subscribe()
    }

    fn trigger_local(&self) {
        for c in &self.children {
            c.trigger_local();
        }
        publish_local(&self.tx);
    }
}

pub fn build_notifier(cfg: &NotifierConfig) -> Result<Arc<dyn ReloadNotifier>, StoreError> {
    let listen = cfg.role != "sender";
    match cfg.notifier_type.as_str() {
        "signal" => {
            let pid = if cfg.signal.pid.is_empty() {
                "/var/run/mcp-gateway.pid"
            } else {
                &cfg.signal.pid
            };
            Ok(Arc::new(SignalNotifier::new(pid, listen)))
        }
        "api" => Ok(Arc::new(ApiNotifier::new(&cfg.api.target_url))),
        "redis" => {
            let topic = if cfg.redis.topic.is_empty() {
                "mcp-gateway:reload"
            } else {
                &cfg.redis.topic
            };
            Ok(Arc::new(RedisNotifier::from_config(&cfg.redis, topic, listen)?))
        }
        "composite" => {
            let mut children: Vec<Arc<dyn ReloadNotifier>> = Vec::new();
            let pid = if cfg.signal.pid.is_empty() {
                "/var/run/mcp-gateway.pid"
            } else {
                &cfg.signal.pid
            };
            children.push(Arc::new(SignalNotifier::new(pid, listen)));
            children.push(Arc::new(ApiNotifier::new(&cfg.api.target_url)));
            if !cfg.redis.addr.is_empty() {
                let topic = if cfg.redis.topic.is_empty() {
                    "mcp-gateway:reload"
                } else {
                    &cfg.redis.topic
                };
                children.push(Arc::new(RedisNotifier::from_config(&cfg.redis, topic, listen)?));
            }
            Ok(Arc::new(CompositeNotifier::new(children)))
        }
        _ => Ok(Arc::new(LocalNotifier::new())),
    }
}
