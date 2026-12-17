use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};

use crate::env::expand_env;
use crate::error::ConfigError;
use crate::mcp::CORSConfig;

pub fn parse_duration_str(raw: &str) -> Result<Duration, ConfigError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(Duration::from_secs(0));
    }
    if let Some(v) = s.strip_suffix("ms") {
        let n: u64 = v
            .trim()
            .parse()
            .map_err(|_| ConfigError::Validation(format!("invalid duration '{raw}'")))?;
        return Ok(Duration::from_millis(n));
    }
    if let Some(v) = s.strip_suffix('s') {
        let n: u64 = v
            .trim()
            .parse()
            .map_err(|_| ConfigError::Validation(format!("invalid duration '{raw}'")))?;
        return Ok(Duration::from_secs(n));
    }
    if let Some(v) = s.strip_suffix('m') {
        let n: u64 = v
            .trim()
            .parse()
            .map_err(|_| ConfigError::Validation(format!("invalid duration '{raw}'")))?;
        return Ok(Duration::from_secs(n * 60));
    }
    if let Some(v) = s.strip_suffix('h') {
        let n: u64 = v
            .trim()
            .parse()
            .map_err(|_| ConfigError::Validation(format!("invalid duration '{raw}'")))?;
        return Ok(Duration::from_secs(n * 3600));
    }
    let n: u64 = s
        .parse()
        .map_err(|_| ConfigError::Validation(format!("invalid duration '{raw}'")))?;
    Ok(Duration::from_secs(n))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SuperAdminConfig {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForwardMcpArgConfig {
    pub key_for_header: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForwardHeaderConfig {
    pub allow_headers: String,
    pub ignore_headers: String,
    pub case_insensitive: bool,
    pub override_existing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForwardConfig {
    pub enabled: bool,
    pub mcp_arg: ForwardMcpArgConfig,
    pub header: ForwardHeaderConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InternalNetworkAccessConfig {
    pub enabled: Option<bool>,
    #[serde(deserialize_with = "deserialize_string_or_vec")]
    pub allowlist: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolAccessConfig {
    pub internal_network: InternalNetworkAccessConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    #[serde(rename = "type")]
    pub db_type: String, // sqlite, postgres, mysql
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub dbname: String,
    pub sslmode: String,
    /// Run versioned schema migrations automatically on startup (defaults to `true` when omitted).
    /// Set to `false` (or `--skip-migrate` / `SKIP_AUTO_MIGRATE=true`) when migrations are executed
    /// ahead of rollout via `bl-mcp-gateway migrate up` or DBA SQL scripts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_migrate: Option<bool>,
}

impl DatabaseConfig {
    pub fn should_auto_migrate(&self) -> bool {
        self.auto_migrate.unwrap_or(true)
    }
    pub fn connection_url(&self) -> String {
        match self.db_type.as_str() {
            "postgres" | "postgresql" => {
                let port = if self.port == 0 { 5432 } else { self.port };
                let ssl = if self.sslmode.is_empty() {
                    "disable"
                } else {
                    &self.sslmode
                };
                format!(
                    "postgres://{}:{}@{}:{}/{}?sslmode={}",
                    self.user, self.password, self.host, port, self.dbname, ssl
                )
            }
            "mysql" => {
                let port = if self.port == 0 { 3306 } else { self.port };
                format!(
                    "mysql://{}:{}@{}:{}/{}",
                    self.user, self.password, self.host, port, self.dbname
                )
            }
            _ => {
                let path = if self.dbname.is_empty() {
                    "./unla.db"
                } else {
                    &self.dbname
                };
                if path == ":memory:" {
                    "sqlite::memory:".to_string()
                } else if path.starts_with("sqlite:") {
                    path.to_string()
                } else {
                    format!("sqlite://{path}?mode=rwc")
                }
            }
        }
    }

    /// Ensures the parent directory for a file-backed SQLite database exists before connecting
    /// (matching `unla/internal/common/config/apiserver.go:75`).
    pub fn ensure_sqlite_parent_dir(&self) -> Result<(), std::io::Error> {
        if !matches!(self.db_type.as_str(), "" | "sqlite" | "sqlite3") {
            return Ok(());
        }
        let raw = if self.dbname.is_empty() {
            "./unla.db"
        } else {
            &self.dbname
        };
        if raw == ":memory:" || raw.starts_with("sqlite::memory:") {
            return Ok(());
        }
        let path_part = raw
            .strip_prefix("sqlite://")
            .or_else(|| raw.strip_prefix("sqlite:"))
            .unwrap_or(raw)
            .split('?')
            .next()
            .unwrap_or(raw);
        if let Some(parent) = std::path::Path::new(path_part).parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageApiConfig {
    pub url: String,
    #[serde(rename = "configJSONPath")]
    pub config_json_path: String,
    pub timeout: String,
    #[serde(rename = "ignoreInvalidConfig")]
    pub ignore_invalid_config: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageDiskConfig {
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    #[serde(rename = "type")]
    pub storage_type: String, // db, disk, api, memory
    pub revision_history_limit: usize,
    pub database: DatabaseConfig,
    pub disk: StorageDiskConfig,
    pub api: StorageApiConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RedisCommonConfig {
    pub cluster_type: String,
    pub addr: String,
    pub master_name: String,
    pub username: String,
    pub password: String,
    pub sentinel_username: String,
    pub sentinel_password: String,
    pub db: i64,
    pub topic: String,
    pub prefix: String,
    pub ttl: String,
}

impl RedisCommonConfig {
    pub fn redis_url(&self) -> String {
        let addr = if self.addr.is_empty() {
            "127.0.0.1:6379"
        } else {
            &self.addr
        };
        let first = addr.split(';').next().unwrap_or(addr).trim();
        if !self.password.is_empty() {
            if !self.username.is_empty() && self.username != "default" {
                format!(
                    "redis://{}:{}@{}/{}",
                    self.username, self.password, first, self.db
                )
            } else {
                format!("redis://:{}@{}/{}", self.password, first, self.db)
            }
        } else {
            format!("redis://{}/{}", first, self.db)
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifierSignalConfig {
    pub signal: String,
    pub pid: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifierApiConfig {
    pub port: u16,
    pub target_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifierConfig {
    pub role: String, // sender, receiver, both
    #[serde(rename = "type")]
    pub notifier_type: String, // signal, api, redis, composite
    pub signal: NotifierSignalConfig,
    pub api: NotifierApiConfig,
    pub redis: RedisCommonConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionConfig {
    #[serde(rename = "type")]
    pub session_type: String, // memory, redis
    pub redis: RedisCommonConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuth2StorageConfig {
    #[serde(rename = "type")]
    pub storage_type: String, // memory, redis
    pub redis: RedisCommonConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OAuth2Config {
    pub issuer: String,
    pub storage: OAuth2StorageConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewayAuthConfig {
    pub oauth2: Option<OAuth2Config>,
    pub cors: Option<CORSConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetricsConfig {
    pub enabled: bool,
    pub path: String,
    pub namespace: String,
    pub buckets: Vec<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraceCaptureSection {
    pub enabled: bool,
    pub body_enabled: bool,
    pub max_body_length: usize,
    pub body_max_length: usize,
    pub max_field_length: usize,
    #[serde(deserialize_with = "deserialize_string_map_flexible")]
    pub include_fields: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraceCaptureConfig {
    pub downstream_error: TraceCaptureSection,
    pub downstream_request: TraceCaptureSection,
    pub downstream_response: TraceCaptureSection,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TracingConfig {
    pub enabled: bool,
    pub service_name: String,
    pub endpoint: String,
    pub protocol: String,
    pub insecure: bool,
    pub sampler_rate: f64,
    pub environment: String,
    #[serde(deserialize_with = "deserialize_string_map_flexible")]
    pub headers: BTreeMap<String, String>,
    pub capture: TraceCaptureConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggerConfig {
    pub level: String,
    pub format: String,
    pub output: String,
    pub file_path: String,
    pub max_size: u64,
    pub max_backups: u64,
    pub max_age: u64,
    pub compress: bool,
    pub color: bool,
    pub stacktrace: bool,
    pub time_zone: String,
    pub time_format: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GatewayAppConfig {
    pub port: u16,
    pub reload_port: u16,
    pub reload_interval: String,
    pub reload_switch: bool,
    pub pid: String,
    pub logger: LoggerConfig,
    pub tracing: TracingConfig,
    pub forward: ForwardConfig,
    pub tool_access: ToolAccessConfig,
    pub storage: StorageConfig,
    pub notifier: NotifierConfig,
    pub session: SessionConfig,
    pub auth: GatewayAuthConfig,
    pub metrics: MetricsConfig,
}

impl GatewayAppConfig {
    pub fn from_yaml_with_env(raw: &str) -> Result<Self, ConfigError> {
        let expanded = expand_env(raw);
        Ok(serde_yaml::from_str(&expanded)?)
    }

    /// Returns the periodic reload interval aligned with `unla/internal/common/config/config.go:208-210`:
    /// any value `<= 1s` (including empty) defaults to `600s`.
    pub fn normalized_reload_interval(&self) -> Duration {
        let parsed = parse_duration_str(&self.reload_interval).unwrap_or_default();
        if parsed <= Duration::from_secs(1) {
            Duration::from_secs(600)
        } else {
            parsed
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JwtConfig {
    pub secret_key: String,
    pub duration: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct I18nConfig {
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebRuntimeAppConfig {
    pub title: String,
    pub logo: String,
    pub logo_dark: String,
    pub api_base_url: String,
    pub ws_base_url: String,
    pub mcp_gateway_base_url: String,
    pub direct_mcp_gateway_modifier: String,
    pub gateway_service_base_url: String,
    pub base_url: String,
    pub debug_mode: bool,
    pub enable_experimental: bool,
    pub llm_config_admin_only: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpRuntimeConfig {
    pub capabilities_refresh_interval: String,
    pub capabilities_cache_ttl: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApiServerAppConfig {
    pub port: u16,
    pub logger: LoggerConfig,
    pub i18n: I18nConfig,
    pub super_admin: SuperAdminConfig,
    pub database: DatabaseConfig,
    pub storage: StorageConfig,
    pub notifier: NotifierConfig,
    pub jwt: JwtConfig,
    pub web: WebRuntimeAppConfig,
    pub mcp: McpRuntimeConfig,
}

impl ApiServerAppConfig {
    pub fn from_yaml_with_env(raw: &str) -> Result<Self, ConfigError> {
        let expanded = expand_env(raw);
        Ok(serde_yaml::from_str(&expanded)?)
    }
}

/// Deserializes either a YAML sequence of strings or a comma-separated string
/// (matching `unla/configs/mcp-gateway.yaml` `allowlist: "127.0.0.1/32,localhost"`).
fn deserialize_string_or_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_yaml::Value::deserialize(deserializer)?;
    match val {
        serde_yaml::Value::Null => Ok(Vec::new()),
        serde_yaml::Value::String(s) => Ok(s
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(ToOwned::to_owned)
            .collect()),
        serde_yaml::Value::Sequence(seq) => Ok(seq
            .into_iter()
            .filter_map(|v| match v {
                serde_yaml::Value::String(s) => {
                    let t = s.trim();
                    (!t.is_empty()).then(|| t.to_string())
                }
                serde_yaml::Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect()),
        _ => Ok(Vec::new()),
    }
}

/// Deserializes Unla's flexible `trace.StringMap`:
/// 1. YAML map (`{ k: v }`)
/// 2. JSON object string (`'{"k":"v"}'`)
/// 3. CSV key=value string (`"k1=v1,k2=v2"`)
fn deserialize_string_map_flexible<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    let val = serde_yaml::Value::deserialize(deserializer)?;
    let mut out = BTreeMap::new();
    match val {
        serde_yaml::Value::Null => {}
        serde_yaml::Value::String(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Ok(out);
            }
            if trimmed.starts_with('{')
                && let Ok(map) = serde_json::from_str::<BTreeMap<String, String>>(trimmed)
            {
                return Ok(map);
            }
            for pair in trimmed.split(',') {
                if let Some((k, v)) = pair.trim().split_once('=') {
                    let k = k.trim();
                    if !k.is_empty() {
                        out.insert(k.to_string(), v.trim().to_string());
                    }
                }
            }
        }
        serde_yaml::Value::Mapping(map) => {
            for (k, v) in map {
                let key = match k {
                    serde_yaml::Value::String(s) => s,
                    other => serde_yaml::to_string(&other)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                };
                let val_str = match v {
                    serde_yaml::Value::String(s) => s,
                    serde_yaml::Value::Bool(b) => b.to_string(),
                    serde_yaml::Value::Number(n) => n.to_string(),
                    serde_yaml::Value::Null => String::new(),
                    other => serde_yaml::to_string(&other)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                };
                if !key.is_empty() {
                    out.insert(key, val_str);
                }
            }
        }
        _ => {}
    }
    Ok(out)
}
