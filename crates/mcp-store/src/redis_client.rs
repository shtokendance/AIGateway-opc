use std::collections::BTreeMap;
use std::sync::Arc;

use mcp_config::app::RedisCommonConfig;
use redis::aio::MultiplexedConnection;
use redis::cluster::ClusterClientBuilder;
use redis::cluster_async::ClusterConnection;
use redis::sentinel::{SentinelClient, SentinelNodeConnectionInfo, SentinelServerType};
use redis::streams::StreamReadReply;
use redis::{FromRedisValue, RedisConnectionInfo, Value};
use tokio::sync::{Mutex, RwLock};

/// Unified async Redis client supporting `single`, `cluster`, and `sentinel`
/// topologies identically to `unla` (`redis.NewUniversalClient`).
///
/// Non-blocking commands share a cached multiplexed connection (`MultiplexedConnection` /
/// `ClusterConnection`, both `Clone` and safe for concurrent pipelining) with automatic
/// reconnect on transport errors. Blocking stream readers (`RedisStreamReader`) allocate
/// their own dedicated persistent connection so `XREAD BLOCK` never head-of-line blocks
/// regular commands.
#[derive(Clone)]
pub struct UniversalRedis {
    inner: RedisBackend,
    shared: Arc<RwLock<Option<UniversalConn>>>,
    connect_lock: Arc<Mutex<()>>,
}

#[derive(Clone)]
enum RedisBackend {
    Single(redis::Client),
    Cluster(redis::cluster::ClusterClient),
    Sentinel(Arc<Mutex<SentinelClient>>),
}

#[derive(Clone)]
enum UniversalConn {
    Single(MultiplexedConnection),
    Cluster(ClusterConnection),
}

impl UniversalConn {
    async fn query_raw<T: FromRedisValue>(&mut self, cmd: &redis::Cmd) -> redis::RedisResult<T> {
        match self {
            UniversalConn::Single(c) => cmd.query_async(c).await,
            UniversalConn::Cluster(c) => cmd.query_async(c).await,
        }
    }

    async fn query<T: FromRedisValue>(&mut self, cmd: &redis::Cmd) -> Result<T, String> {
        self.query_raw(cmd).await.map_err(|e| format!("redis cmd: {e}"))
    }
}

fn is_reconnectable_redis_err(e: &redis::RedisError) -> bool {
    e.is_io_error()
        || e.is_connection_dropped()
        || e.is_connection_refusal()
        || e.is_timeout()
        || e.is_cluster_error()
}

/// Splits semicolon/comma-separated Redis node addresses (matching `unla/pkg/utils:SplitByMultipleDelimiters`).
pub fn split_redis_addrs(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = raw
        .split([';', ','])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    if out.is_empty() {
        out.push("127.0.0.1:6379".to_string());
    }
    out
}

fn format_node_url(addr: &str, username: &str, password: &str, db: Option<i64>) -> String {
    if addr.starts_with("redis://") || addr.starts_with("rediss://") {
        return addr.to_string();
    }
    let auth = if !password.is_empty() {
        if !username.is_empty() && username != "default" {
            format!("{username}:{password}@")
        } else {
            format!(":{password}@")
        }
    } else if !username.is_empty() && username != "default" {
        format!("{username}:@")
    } else {
        String::new()
    };
    match db {
        Some(d) => format!("redis://{auth}{addr}/{d}"),
        None => format!("redis://{auth}{addr}"),
    }
}

impl UniversalRedis {
    /// Constructs a `UniversalRedis` from Unla's `RedisCommonConfig` (`single` / `cluster` / `sentinel`).
    pub fn from_config(cfg: &RedisCommonConfig) -> Result<Self, String> {
        let addrs = split_redis_addrs(&cfg.addr);
        let ctype = cfg.cluster_type.trim().to_ascii_lowercase();
        match ctype.as_str() {
            "cluster" => {
                // Cluster mode does not support SELECT db (matching Unla `if clusterType != "cluster"`).
                let urls: Vec<String> = addrs.iter().map(|a| format_node_url(a, "", "", None)).collect();
                let mut builder = ClusterClientBuilder::new(urls);
                if !cfg.username.is_empty() && cfg.username != "default" {
                    builder = builder.username(cfg.username.clone());
                }
                if !cfg.password.is_empty() {
                    builder = builder.password(cfg.password.clone());
                }
                let client = builder
                    .build()
                    .map_err(|e| format!("redis cluster client init: {e}"))?;
                Ok(Self::new_with_backend(RedisBackend::Cluster(client)))
            }
            "sentinel" => {
                if cfg.master_name.trim().is_empty() {
                    return Err("redis sentinel requires master_name".into());
                }
                let sentinel_urls: Vec<String> = addrs
                    .iter()
                    .map(|a| format_node_url(a, &cfg.sentinel_username, &cfg.sentinel_password, None))
                    .collect();
                let master_info = SentinelNodeConnectionInfo {
                    tls_mode: None,
                    redis_connection_info: Some(RedisConnectionInfo {
                        db: cfg.db,
                        username: (!cfg.username.is_empty() && cfg.username != "default")
                            .then(|| cfg.username.clone()),
                        password: (!cfg.password.is_empty()).then(|| cfg.password.clone()),
                        ..Default::default()
                    }),
                };
                let client = SentinelClient::build(
                    sentinel_urls,
                    cfg.master_name.clone(),
                    Some(master_info),
                    SentinelServerType::Master,
                )
                .map_err(|e| format!("redis sentinel client init: {e}"))?;
                Ok(Self::new_with_backend(RedisBackend::Sentinel(Arc::new(
                    Mutex::new(client),
                ))))
            }
            _ => {
                let url = format_node_url(&addrs[0], &cfg.username, &cfg.password, Some(cfg.db));
                Self::from_url(&url)
            }
        }
    }

    fn new_with_backend(inner: RedisBackend) -> Self {
        Self {
            inner,
            shared: Arc::new(RwLock::new(None)),
            connect_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Constructs a single-node `UniversalRedis` from a standard `redis://` URL.
    pub fn from_url(url: &str) -> Result<Self, String> {
        let client = redis::Client::open(url).map_err(|e| format!("redis single client init: {e}"))?;
        Ok(Self::new_with_backend(RedisBackend::Single(client)))
    }

    pub fn mode_name(&self) -> &'static str {
        match &self.inner {
            RedisBackend::Single(_) => "single",
            RedisBackend::Cluster(_) => "cluster",
            RedisBackend::Sentinel(_) => "sentinel",
        }
    }

    async fn fresh_conn(&self) -> Result<UniversalConn, String> {
        match &self.inner {
            RedisBackend::Single(c) => c
                .get_multiplexed_async_connection()
                .await
                .map(UniversalConn::Single)
                .map_err(|e| format!("redis single connect: {e}")),
            RedisBackend::Cluster(c) => c
                .get_async_connection()
                .await
                .map(UniversalConn::Cluster)
                .map_err(|e| format!("redis cluster connect: {e}")),
            RedisBackend::Sentinel(s) => s
                .lock()
                .await
                .get_async_connection()
                .await
                .map(UniversalConn::Single)
                .map_err(|e| format!("redis sentinel connect: {e}")),
        }
    }

    async fn shared_conn(&self) -> Result<UniversalConn, String> {
        if let Some(c) = self.shared.read().await.as_ref() {
            return Ok(c.clone());
        }
        let _guard = self.connect_lock.lock().await;
        if let Some(c) = self.shared.read().await.as_ref() {
            return Ok(c.clone());
        }
        let conn = self.fresh_conn().await?;
        *self.shared.write().await = Some(conn.clone());
        Ok(conn)
    }

    async fn query_shared<T: FromRedisValue>(&self, cmd: &redis::Cmd) -> Result<T, String> {
        let mut c = self.shared_conn().await?;
        match c.query_raw(cmd).await {
            Ok(v) => Ok(v),
            Err(e) if is_reconnectable_redis_err(&e) => {
                *self.shared.write().await = None;
                let mut fresh = self.shared_conn().await?;
                fresh.query(cmd).await
            }
            Err(e) => Err(format!("redis cmd: {e}")),
        }
    }

    pub async fn ping(&self) -> Result<(), String> {
        let _: String = self.query_shared(&redis::cmd("PING")).await?;
        Ok(())
    }

    pub async fn get_string(&self, key: &str) -> Result<Option<String>, String> {
        self.query_shared(redis::cmd("GET").arg(key)).await
    }

    pub async fn set_string(&self, key: &str, value: &str, ttl_secs: Option<u64>) -> Result<(), String> {
        let mut cmd = redis::cmd("SET");
        cmd.arg(key).arg(value);
        if let Some(ttl) = ttl_secs
            && ttl > 0
        {
            cmd.arg("EX").arg(ttl);
        }
        let _: () = self.query_shared(&cmd).await?;
        Ok(())
    }

    pub async fn del(&self, key: &str) -> Result<i64, String> {
        self.query_shared(redis::cmd("DEL").arg(key)).await
    }

    pub async fn exists(&self, key: &str) -> Result<bool, String> {
        let n: i64 = self.query_shared(redis::cmd("EXISTS").arg(key)).await?;
        Ok(n > 0)
    }

    pub async fn expire(&self, key: &str, ttl_secs: u64) -> Result<(), String> {
        if ttl_secs == 0 {
            return Ok(());
        }
        let _: i64 = self
            .query_shared(redis::cmd("EXPIRE").arg(key).arg(ttl_secs))
            .await?;
        Ok(())
    }

    pub async fn sadd(&self, key: &str, member: &str) -> Result<(), String> {
        let _: i64 = self.query_shared(redis::cmd("SADD").arg(key).arg(member)).await?;
        Ok(())
    }

    pub async fn srem(&self, key: &str, member: &str) -> Result<i64, String> {
        self.query_shared(redis::cmd("SREM").arg(key).arg(member)).await
    }

    pub async fn sismember(&self, key: &str, member: &str) -> Result<bool, String> {
        let n: i64 = self
            .query_shared(redis::cmd("SISMEMBER").arg(key).arg(member))
            .await?;
        Ok(n > 0)
    }

    /// Appends an entry to a Redis Stream with exact `MAXLEN`, matching Unla's
    /// `XADD <stream> MAXLEN <n> * <k1> <v1> ...`.
    pub async fn xadd_maxlen(
        &self,
        stream: &str,
        maxlen: usize,
        fields: &[(&str, &str)],
    ) -> Result<String, String> {
        let mut cmd = redis::cmd("XADD");
        cmd.arg(stream);
        if maxlen > 0 {
            cmd.arg("MAXLEN").arg(maxlen);
        }
        cmd.arg("*");
        for (k, v) in fields {
            cmd.arg(*k).arg(*v);
        }
        self.query_shared(&cmd).await
    }

    /// Reads new entries from a Redis Stream (`XREAD BLOCK <ms> COUNT 10 STREAMS <stream> <last_id>`),
    /// matching Unla's `XRead` loop across Single, Cluster, and Sentinel topologies.
    pub async fn xread_block(
        &self,
        stream: &str,
        last_id: &str,
        block_ms: usize,
    ) -> Result<Vec<(String, BTreeMap<String, String>)>, String> {
        let mut c = self.fresh_conn().await?;
        xread_block_on_conn(&mut c, stream, last_id, block_ms).await
    }

    /// Creates a persistent [`RedisStreamReader`] that reuses a single Redis connection across
    /// `XREAD BLOCK` cycles and reconnects automatically on transport errors.
    pub fn stream_reader(&self) -> RedisStreamReader {
        RedisStreamReader {
            client: self.clone(),
            conn: None,
        }
    }
}

/// Persistent Redis Streams reader holding a single connection across `XREAD BLOCK` cycles
/// so background listeners avoid per-cycle TCP handshakes, `AUTH`, and `SELECT` overhead.
pub struct RedisStreamReader {
    client: UniversalRedis,
    conn: Option<UniversalConn>,
}

impl RedisStreamReader {
    pub async fn xread_block(
        &mut self,
        stream: &str,
        last_id: &str,
        block_ms: usize,
    ) -> Result<Vec<(String, BTreeMap<String, String>)>, String> {
        if self.conn.is_none() {
            self.conn = Some(self.client.fresh_conn().await?);
        }
        let conn = self
            .conn
            .as_mut()
            .ok_or_else(|| "redis stream connection unavailable".to_string())?;
        match xread_block_on_conn(conn, stream, last_id, block_ms).await {
            Ok(entries) => Ok(entries),
            Err(e) => {
                self.conn = None;
                Err(e)
            }
        }
    }
}

async fn xread_block_on_conn(
    conn: &mut UniversalConn,
    stream: &str,
    last_id: &str,
    block_ms: usize,
) -> Result<Vec<(String, BTreeMap<String, String>)>, String> {
    let mut cmd = redis::cmd("XREAD");
    cmd.arg("COUNT")
        .arg(10)
        .arg("BLOCK")
        .arg(block_ms)
        .arg("STREAMS")
        .arg(stream)
        .arg(last_id);
    let reply: Option<StreamReadReply> = conn.query(&cmd).await?;
    let mut out = Vec::new();
    if let Some(sr) = reply {
        for sk in sr.keys {
            for sid in sk.ids {
                let mut map = BTreeMap::new();
                for (k, v) in sid.map {
                    if let Some(s) = redis_val_to_string(&v) {
                        map.insert(k, s);
                    }
                }
                out.push((sid.id, map));
            }
        }
    }
    Ok(out)
}

fn redis_val_to_string(v: &Value) -> Option<String> {
    match v {
        Value::BulkString(b) => Some(String::from_utf8_lossy(b).into_owned()),
        Value::SimpleString(s) => Some(s.clone()),
        Value::Int(i) => Some(i.to_string()),
        _ => None,
    }
}
