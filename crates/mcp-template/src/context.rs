use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Canonicalize an HTTP header name to Go's `textproto.CanonicalMIMEHeaderKey` format
/// (e.g. `x-api-key` -> `X-Api-Key`, `authorization` -> `Authorization`).
pub fn canonical_header_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper_next = true;
    for ch in key.chars() {
        if upper_next {
            out.extend(ch.to_uppercase());
            upper_next = false;
        } else {
            out.extend(ch.to_lowercase());
        }
        if ch == '-' {
            upper_next = true;
        }
    }
    out
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RequestWrapper {
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub query: BTreeMap<String, String>,
    #[serde(default)]
    pub cookies: BTreeMap<String, String>,
    #[serde(default)]
    pub path: BTreeMap<String, String>,
    #[serde(default)]
    pub body: Map<String, Value>,
    #[serde(default)]
    pub claims: BTreeMap<String, Value>,
    #[serde(default)]
    pub jwt_verified: bool,
}

impl RequestWrapper {
    /// Insert a header storing its Go-canonical MIME key (`X-Api-Key`, `Authorization`, etc.).
    pub fn insert_header(&mut self, key: impl AsRef<str>, value: String) {
        self.headers.insert(canonical_header_key(key.as_ref()), value);
    }

    /// Merge a base session RequestWrapper (e.g. from initial `GET /sse` or `initialize`)
    /// with a live per-request RequestWrapper (`live` overrides `self` on key conflicts),
    /// matching `unla/internal/core/sse.go:mergeRequestInfo`.
    pub fn merge(&self, live: &RequestWrapper) -> RequestWrapper {
        let mut merged = self.clone();
        for (k, v) in &live.headers {
            merged.headers.insert(k.clone(), v.clone());
        }
        for (k, v) in &live.query {
            merged.query.insert(k.clone(), v.clone());
        }
        for (k, v) in &live.cookies {
            merged.cookies.insert(k.clone(), v.clone());
        }
        for (k, v) in &live.path {
            merged.path.insert(k.clone(), v.clone());
        }
        for (k, v) in &live.body {
            merged.body.insert(k.clone(), v.clone());
        }
        if live.jwt_verified {
            merged.claims = live.claims.clone();
            merged.jwt_verified = true;
        }
        merged
    }
}

/// Normalize top-level string argument values that contain valid JSON objects or arrays
/// into parsed `Value::Object`/`Value::Array`, matching `unla/internal/template/context.go:NormalizeJSONStringValues`.
pub fn normalize_json_string_values(args: &mut Map<String, Value>) {
    for val in args.values_mut() {
        if let Value::String(s) = val {
            let trimmed = s.trim();
            if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                if let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
                    && matches!(parsed, Value::Object(_) | Value::Array(_))
                {
                    *val = parsed;
                }
            }
        }
    }
}

/// Preprocess tool arguments matching `unla/internal/core/tool.go:preprocessArgs` /
/// `unla/internal/template/context.go`: serialize top-level arrays/objects? Wait:
/// In Unla (`tool.go:355-372`), `preprocessArgs` marshals slice (`[]any`) values to JSON strings
/// so `{{.Args.items}}` or `{{fromJSON .Args.items}}` works uniformly.
pub fn preprocess_args(args: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::with_capacity(args.len());
    for (k, v) in args {
        match v {
            Value::Array(_) => {
                if let Ok(s) = serde_json::to_string(v) {
                    out.insert(k.clone(), Value::String(s));
                } else {
                    out.insert(k.clone(), v.clone());
                }
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

/// Recursively preprocess response JSON data matching `unla/internal/core/tool.go:preprocessResponseData`
/// (`map[string]any` keys kept as map, nested `[]any` converted to JSON strings for `fromJSON`,
/// while keeping root `Value::Array` as-is if root itself is an array or converting nested slices).
/// Wait: in Unla `handler.go` / `tool.go`, `preprocessResponseData` keeps `Value::Object` fields
/// as structured maps so `{{.Response.Data.foo}}` and `{{range .Response.Data.items}}` BOTH work!
/// Let's preserve `Value::Array` as `Value::Array` (while `fromJSON` ALSO accepts already-parsed Arrays/Objects!).
pub fn preprocess_response_data(val: Value) -> Value {
    val
}

#[derive(Clone, Default)]
pub struct ResponseWrapper {
    pub data: Value,
    pub body: String,
}

/// Template evaluation context matching `unla/internal/template/context.go`.
#[derive(Clone)]
pub struct TemplateContext {
    pub args: Map<String, Value>,
    pub config: BTreeMap<String, String>,
    pub request: RequestWrapper,
    pub response: ResponseWrapper,
    pub env_lookup: EnvLookup,
}

impl Default for TemplateContext {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateContext {
    pub fn new() -> Self {
        Self {
            args: Map::new(),
            config: BTreeMap::new(),
            request: RequestWrapper::default(),
            response: ResponseWrapper::default(),
            env_lookup: Arc::new(|k| std::env::var(k).ok()),
        }
    }

    pub fn with_env_map(mut self, vars: BTreeMap<String, String>) -> Self {
        self.env_lookup = Arc::new(move |k| vars.get(k).cloned());
        self
    }

    pub fn to_root_value(&self) -> Value {
        let mut root = Map::new();
        root.insert("Args".into(), Value::Object(self.args.clone()));

        let cfg: Map<String, Value> = self
            .config
            .iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect();
        root.insert("Config".into(), Value::Object(cfg));

        let mut req = Map::new();
        req.insert("Headers".into(), str_map_to_value(&self.request.headers));
        req.insert("Query".into(), str_map_to_value(&self.request.query));
        req.insert("Cookies".into(), str_map_to_value(&self.request.cookies));
        req.insert("Path".into(), str_map_to_value(&self.request.path));
        req.insert("Body".into(), Value::Object(self.request.body.clone()));
        let claims_map: Map<String, Value> = self
            .request
            .claims
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        req.insert("Claims".into(), Value::Object(claims_map));
        root.insert("Request".into(), Value::Object(req));

        let mut resp = Map::new();
        resp.insert("Data".into(), self.response.data.clone());
        resp.insert("Body".into(), Value::String(self.response.body.clone()));
        root.insert("Response".into(), Value::Object(resp));

        Value::Object(root)
    }
}

fn str_map_to_value(map: &BTreeMap<String, String>) -> Value {
    Value::Object(
        map.iter()
            .map(|(k, v)| (k.clone(), Value::String(v.clone())))
            .collect(),
    )
}
