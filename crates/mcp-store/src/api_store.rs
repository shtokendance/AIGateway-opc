use std::time::Duration;

use mcp_config::app::{StorageApiConfig, parse_duration_str};
use mcp_config::mcp::MCPConfig;
use serde_json::Value;

use crate::error::StoreError;
use crate::store::{BoxFuture, ConfigStore, MCPConfigVersion};

/// Read-only `ConfigStore` backed by a remote HTTP JSON API (`storage.type = "api"`).
#[derive(Clone)]
pub struct ApiStore {
    client: reqwest::Client,
    url: String,
    config_json_path: String,
    ignore_invalid: bool,
}

impl ApiStore {
    pub fn new(cfg: &StorageApiConfig) -> Result<Self, StoreError> {
        let timeout = parse_duration_str(&cfg.timeout).unwrap_or(Duration::from_secs(30));
        let client = reqwest::Client::builder()
            .timeout(if timeout.is_zero() {
                Duration::from_secs(30)
            } else {
                timeout
            })
            .build()
            .map_err(|e| StoreError::Internal(format!("api store client: {e}")))?;

        Ok(Self {
            client,
            url: cfg.url.clone(),
            config_json_path: cfg.config_json_path.clone(),
            ignore_invalid: cfg.ignore_invalid_config,
        })
    }

    async fn fetch_all(&self) -> Result<Vec<MCPConfig>, StoreError> {
        if self.url.is_empty() {
            return Ok(Vec::new());
        }
        let resp = self
            .client
            .get(&self.url)
            .send()
            .await
            .map_err(|e| StoreError::Internal(format!("api store fetch: {e}")))?;
        if !resp.status().is_success() {
            return Err(StoreError::Internal(format!(
                "api store status {}",
                resp.status()
            )));
        }
        let root: Value = resp
            .json()
            .await
            .map_err(|e| StoreError::Internal(format!("api store json: {e}")))?;

        let target = extract_gjson_path(&root, &self.config_json_path);
        let arr = target
            .as_array()
            .ok_or_else(|| StoreError::Internal("api store target is not an array".into()))?;

        let mut out = Vec::new();
        for item in arr {
            match serde_json::from_value::<MCPConfig>(item.clone()) {
                Ok(mut cfg) => {
                    if let Err(e) = cfg.validate() {
                        if self.ignore_invalid {
                            tracing::warn!(error = %e, "ignoring invalid config from api store");
                            continue;
                        }
                        return Err(e.into());
                    }
                    if cfg.tenant.trim().is_empty() {
                        cfg.tenant = "default".into();
                    }
                    out.push(cfg);
                }
                Err(e) => {
                    if self.ignore_invalid {
                        tracing::warn!(error = %e, "ignoring unparseable config from api store");
                        continue;
                    }
                    return Err(StoreError::Internal(format!("api store item decode: {e}")));
                }
            }
        }
        Ok(out)
    }
}

/// Extracts a nested JSON value using Unla's `gjson` path subset:
/// supports dot-separated keys (`data.configs`), numeric array indices (`data.0.configs`),
/// and `#` array projection (`items.#.config` or `items.#`).
pub fn extract_gjson_path(root: &Value, path: &str) -> Value {
    let segs: Vec<&str> = path.trim().split('.').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return root.clone();
    }
    eval_gjson_segments(root, &segs)
}

fn eval_gjson_segments(cur: &Value, segs: &[&str]) -> Value {
    let Some((&head, tail)) = segs.split_first() else {
        return cur.clone();
    };
    if head == "#" {
        let Some(arr) = cur.as_array() else {
            return Value::Null;
        };
        if tail.is_empty() {
            return Value::Array(arr.clone());
        }
        let mut projected = Vec::new();
        for item in arr {
            let v = eval_gjson_segments(item, tail);
            if !v.is_null() {
                projected.push(v);
            }
        }
        return Value::Array(projected);
    }
    if let Some(arr) = cur.as_array()
        && let Ok(idx) = head.parse::<usize>()
    {
        return arr
            .get(idx)
            .map(|next| eval_gjson_segments(next, tail))
            .unwrap_or(Value::Null);
    }
    if let Some(next) = cur.get(head) {
        return eval_gjson_segments(next, tail);
    }
    Value::Null
}

impl ConfigStore for ApiStore {
    fn list(&self, tenant: Option<&str>) -> BoxFuture<'_, Result<Vec<MCPConfig>, StoreError>> {
        let tenant = tenant.map(ToOwned::to_owned);
        Box::pin(async move {
            let all = self.fetch_all().await?;
            Ok(match tenant {
                Some(t) => all.into_iter().filter(|c| c.tenant == t).collect(),
                None => all,
            })
        })
    }

    fn get(&self, tenant: &str, name: &str) -> BoxFuture<'_, Result<Option<MCPConfig>, StoreError>> {
        let tenant = if tenant.trim().is_empty() {
            "default"
        } else {
            tenant
        }
        .to_string();
        let name = name.to_string();
        Box::pin(async move {
            let all = self.fetch_all().await?;
            Ok(all.into_iter().find(|c| c.tenant == tenant && c.name == name))
        })
    }

    fn create(&self, _cfg: MCPConfig, _actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(async { Err(StoreError::Internal("api store is read-only".into())) })
    }

    fn update(&self, _cfg: MCPConfig, _actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(async { Err(StoreError::Internal("api store is read-only".into())) })
    }

    fn delete(&self, _tenant: &str, _name: &str, _actor: &str) -> BoxFuture<'_, Result<(), StoreError>> {
        Box::pin(async { Err(StoreError::Internal("api store is read-only".into())) })
    }

    fn list_versions(
        &self,
        _tenant: &str,
        _name: &str,
    ) -> BoxFuture<'_, Result<Vec<MCPConfigVersion>, StoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn activate_version(
        &self,
        _tenant: &str,
        _name: &str,
        _version: i32,
        _actor: &str,
    ) -> BoxFuture<'_, Result<MCPConfig, StoreError>> {
        Box::pin(async { Err(StoreError::Internal("api store is read-only".into())) })
    }

    fn clear_history(&self, _tenant: &str, _name: &str) -> BoxFuture<'_, Result<u64, StoreError>> {
        Box::pin(async { Err(StoreError::Internal("api store is read-only".into())) })
    }
}
