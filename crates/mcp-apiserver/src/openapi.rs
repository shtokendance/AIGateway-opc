use std::collections::{BTreeMap, HashSet};

use mcp_config::mcp::{
    ArgConfig, CORSConfig, ItemsConfig, MCPConfig, RouterConfig, ServerConfig, ToolConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

/// Parsed OpenAPI / Swagger metadata returned for UI preview before final import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenApiMetadata {
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    pub spec_version: String,
    pub base_url: String,
    pub tools_count: usize,
    pub suggested_prefix: String,
}

/// Optional user overrides when converting an OpenAPI spec into an `MCPConfig`.
#[derive(Debug, Clone, Default)]
pub struct OpenApiImportOptions<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub version: Option<&'a str>,
    pub tenant: &'a str,
    pub tenant_prefix: &'a str,
    pub prefix: &'a str,
}

/// Parses an OpenAPI 3.x / Swagger 2.0 JSON or YAML document and extracts service metadata
/// (name, title, description, version, base URL, tool count) without mutating any store.
pub fn extract_openapi_metadata(raw: &str) -> Result<OpenApiMetadata, String> {
    let doc = parse_openapi_doc(raw)?;
    let title = scalar_to_string(&doc["info"]["title"]).unwrap_or_default();
    let name = sanitize_service_name(&title);
    let description = extract_description(&doc);
    let version = extract_version(&doc);
    let spec_version = scalar_to_string(&doc["openapi"])
        .or_else(|| scalar_to_string(&doc["swagger"]))
        .unwrap_or_default();
    let base_url = extract_base_url(&doc);
    let tools_count = count_operations(&doc);
    let suggested_prefix = if name.is_empty() {
        String::new()
    } else {
        url_safe_slug(&name)
    };

    Ok(OpenApiMetadata {
        name,
        title,
        description,
        version,
        spec_version,
        base_url,
        tools_count,
        suggested_prefix,
    })
}

/// Converts an OpenAPI 3.x / Swagger 2.0 JSON or YAML specification into an `unla`-compatible `MCPConfig`.
pub fn import_openapi_spec(raw: &str, name: &str, tenant: &str, prefix: &str) -> Result<MCPConfig, String> {
    import_openapi_spec_with_tenant_prefix(raw, name, tenant, "/gateway", prefix)
}

/// Converts an OpenAPI 3.x / Swagger 2.0 spec using the tenant's configured `tenant_prefix`
/// (aligned with `unla/pkg/openapi/converter.go` and `unla/internal/apiserver/handler/openapi.go`).
pub fn import_openapi_spec_with_tenant_prefix(
    raw: &str,
    name: &str,
    tenant: &str,
    tenant_prefix: &str,
    prefix: &str,
) -> Result<MCPConfig, String> {
    let explicit_name = (!name.trim().is_empty()).then_some(name);
    import_openapi_spec_with_options(
        raw,
        &OpenApiImportOptions {
            name: explicit_name,
            description: None,
            version: None,
            tenant,
            tenant_prefix,
            prefix,
        },
    )
}

/// Converts an OpenAPI 3.x / Swagger 2.0 spec with optional user-edited overrides for
/// `name`, `description`, and `version`.
pub fn import_openapi_spec_with_options(
    raw: &str,
    opts: &OpenApiImportOptions<'_>,
) -> Result<MCPConfig, String> {
    let doc = parse_openapi_doc(raw)?;

    let resolved_name = match opts.name {
        Some(explicit) => {
            let trimmed = explicit.trim();
            if trimmed.is_empty() {
                return Err("service name is required".to_string());
            }
            if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
                return Err("service name cannot contain path separators".to_string());
            }
            if trimmed.chars().count() > 50 {
                return Err(format!(
                    "service name '{trimmed}' exceeds maximum length of 50 characters"
                ));
            }
            trimmed.to_string()
        }
        None => scalar_to_string(&doc["info"]["title"])
            .map(|t| sanitize_service_name(&t))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "imported-api".to_string()),
    };

    let resolved_description = match opts.description {
        Some(explicit) => explicit.trim().to_string(),
        None => extract_description(&doc),
    };

    let resolved_version = match opts.version {
        Some(explicit) => explicit.trim().to_string(),
        None => extract_version(&doc),
    };

    let base_prefix = {
        let tp = opts.tenant_prefix.trim().trim_end_matches('/');
        if tp.is_empty() {
            String::new()
        } else if tp.starts_with('/') {
            tp.to_string()
        } else {
            format!("/{tp}")
        }
    };

    let resolved_prefix = {
        let p = opts.prefix.trim().trim_end_matches('/');
        if p.is_empty() {
            let slug = url_safe_slug(&resolved_name);
            format!("{base_prefix}/{slug}")
        } else if !base_prefix.is_empty() && (p == base_prefix || p.starts_with(&format!("{base_prefix}/"))) {
            p.to_string()
        } else {
            let clean = p.trim_start_matches('/');
            format!("{base_prefix}/{clean}")
        }
    };

    let base_url = extract_base_url(&doc);

    let mut server_cfg = BTreeMap::new();
    server_cfg.insert("url".to_string(), base_url);

    let mut tools = Vec::new();
    let mut allowed = Vec::new();

    if let Some(paths) = doc["paths"].as_object() {
        for (path, path_item) in paths {
            let Some(ops) = path_item.as_object() else {
                continue;
            };
            let path_params = path_item["parameters"].as_array();
            for (method, op) in ops {
                let upper = method.to_uppercase();
                if !matches!(upper.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH") {
                    continue;
                }
                let tool_name = op["operationId"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| build_default_operation_id(method, path));
                let desc = op["description"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| op["summary"].as_str())
                    .unwrap_or("")
                    .to_string();

                let mut headers = BTreeMap::new();
                headers.insert("Content-Type".to_string(), "application/json".to_string());
                headers.insert(
                    "Authorization".to_string(),
                    "{{.Request.Headers.Authorization}}".to_string(),
                );

                // Separate buckets to preserve Unla order: path -> query -> body -> header (`converter.go:245-248`)
                let mut path_args = Vec::new();
                let mut query_args = Vec::new();
                let mut body_args = Vec::new();
                let mut header_args = Vec::new();
                let mut form_args = Vec::new();

                let mut all_params: Vec<&Value> = Vec::new();
                if let Some(pp) = path_params {
                    all_params.extend(pp.iter());
                }
                if let Some(op_p) = op["parameters"].as_array() {
                    all_params.extend(op_p.iter());
                }

                let mut request_body = String::new();
                let mut body_fields: Vec<String> = Vec::new();
                for p in &all_params {
                    let resolved_p = resolve_ref(&doc, p);
                    let pname = resolved_p["name"].as_str().unwrap_or("").to_string();
                    if pname.is_empty() {
                        continue;
                    }
                    let raw_in = resolved_p["in"].as_str().unwrap_or("query");
                    if raw_in == "body" {
                        if let Some(schema_val) = resolved_p.get("schema") {
                            collect_body_schema(
                                &doc,
                                schema_val,
                                resolved_p["required"].as_bool().unwrap_or(false),
                                "body",
                                &mut body_args,
                                &mut body_fields,
                            );
                        }
                        continue;
                    }
                    let pos = match raw_in {
                        "path" => "path",
                        "header" => "header",
                        "formData" => "form-data",
                        _ => "query",
                    };
                    if pos == "header" {
                        headers.insert(pname.clone(), format!("{{{{.Args.{pname}}}}}"));
                    }
                    let param_schema = resolved_p.get("schema").map(|s| resolve_ref(&doc, s));
                    let arg_type = param_schema
                        .and_then(extract_schema_type)
                        .or_else(|| extract_schema_type(resolved_p))
                        .unwrap_or_else(|| "string".to_string());
                    let items = if arg_type == "array" {
                        param_schema
                            .and_then(|s| s.get("items"))
                            .filter(|v| v.is_object())
                            .map(|it| build_nested_items(&doc, it))
                            .or_else(|| {
                                resolved_p
                                    .get("items")
                                    .filter(|v| v.is_object())
                                    .map(|it| build_nested_items(&doc, it))
                            })
                    } else {
                        None
                    };
                    let default_val = param_schema
                        .and_then(|s| s.get("default"))
                        .filter(|v| !v.is_null())
                        .map(|v| v.as_str().map(ToOwned::to_owned).unwrap_or_else(|| v.to_string()))
                        .unwrap_or_default();

                    let arg = ArgConfig {
                        name: pname,
                        position: pos.to_string(),
                        required: pos == "path" || resolved_p["required"].as_bool().unwrap_or(false),
                        arg_type,
                        description: resolved_p["description"].as_str().unwrap_or("").to_string(),
                        default: default_val,
                        items,
                    };
                    match pos {
                        "path" => path_args.push(arg),
                        "query" => query_args.push(arg),
                        "header" => header_args.push(arg),
                        _ => form_args.push(arg),
                    }
                }

                if let Some(req_body) = op.get("requestBody") {
                    let rb = resolve_ref(&doc, req_body);
                    let rb_required = rb["required"].as_bool().unwrap_or(false);
                    if let Some(schema_val) = rb["content"]["application/json"].get("schema") {
                        collect_body_schema(
                            &doc,
                            schema_val,
                            rb_required,
                            "body",
                            &mut body_args,
                            &mut body_fields,
                        );
                    } else if let Some(schema_val) = rb["content"]["multipart/form-data"]
                        .get("schema")
                        .or_else(|| rb["content"]["application/x-www-form-urlencoded"].get("schema"))
                    {
                        headers.remove("Content-Type");
                        let mut ignored = Vec::new();
                        collect_body_schema(
                            &doc,
                            schema_val,
                            rb_required,
                            "form-data",
                            &mut form_args,
                            &mut ignored,
                        );
                    }
                }

                if !body_fields.is_empty() {
                    request_body = format!("{{\n    {}\n}}", body_fields.join(",\n    "));
                }

                let mut args = Vec::with_capacity(
                    path_args.len()
                        + query_args.len()
                        + body_args.len()
                        + form_args.len()
                        + header_args.len(),
                );
                args.extend(path_args);
                args.extend(query_args);
                args.extend(body_args);
                args.extend(form_args);
                args.extend(header_args);

                // Replace OpenAPI `{param}` with Go template `{{.Args.param}}`
                let mut tmpl_path = path.clone();
                for arg in &args {
                    if arg.position == "path" {
                        tmpl_path = tmpl_path.replace(
                            &format!("{{{}}}", arg.name),
                            &format!("{{{{.Args.{}}}}}", arg.name),
                        );
                    }
                }

                allowed.push(tool_name.clone());
                tools.push(ToolConfig {
                    name: tool_name,
                    description: (!desc.is_empty()).then_some(desc),
                    method: upper,
                    endpoint: format!("{{{{.Config.url}}}}{tmpl_path}"),
                    proxy: None,
                    headers,
                    args,
                    request_body,
                    response_body: "{{.Response.Body}}".to_string(),
                    input_schema: None,
                    annotations: None,
                    meta: None,
                });
            }
        }
    }

    let cors = CORSConfig {
        allow_origins: vec!["*".to_string()],
        allow_methods: vec!["GET".into(), "POST".into(), "OPTIONS".into()],
        allow_headers: vec![
            "Content-Type".into(),
            "Authorization".into(),
            "Mcp-Session-Id".into(),
            "MCP-Protocol-Version".into(),
            "Mcp-Method".into(),
            "Mcp-Name".into(),
        ],
        expose_headers: vec!["Mcp-Session-Id".into(), "MCP-Protocol-Version".into()],
        allow_credentials: true,
    };

    Ok(MCPConfig {
        name: resolved_name.clone(),
        tenant: opts.tenant.to_string(),
        created_at: None,
        updated_at: None,
        deleted_at: None,
        routers: vec![RouterConfig {
            server: resolved_name.clone(),
            prefix: resolved_prefix,
            sse_prefix: None,
            cors: Some(cors),
            auth: None,
        }],
        servers: vec![ServerConfig {
            name: resolved_name,
            description: resolved_description,
            version: resolved_version,
            instructions: None,
            allowed_tools: allowed,
            config: server_cfg,
        }],
        tools,
        prompts: Vec::new(),
        mcp_servers: Vec::new(),
    })
}

/// Parses JSON or YAML OpenAPI specification into `serde_json::Value`, supporting
/// UTF-8 BOM, YAML integer/boolean mapping keys (such as `responses: { 200: ... }`),
/// and YAML merge keys (`<<`).
fn parse_openapi_doc(raw: &str) -> Result<Value, String> {
    let clean = raw.trim_start_matches('\u{feff}').trim();
    if clean.is_empty() {
        return Err("invalid openapi spec: empty document".to_string());
    }
    let doc = match serde_json::from_str::<Value>(clean) {
        Ok(v) => v,
        Err(_) => {
            let yaml_val = serde_yaml::from_str::<serde_yaml::Value>(clean)
                .map_err(|e| format!("invalid openapi spec: {e}"))?;
            yaml_to_json_value(&yaml_val)
        }
    };
    let Some(obj) = doc.as_object() else {
        return Err("invalid openapi spec: root must be an object".to_string());
    };
    if !obj.contains_key("openapi")
        && !obj.contains_key("swagger")
        && !obj.contains_key("paths")
        && !obj.contains_key("info")
    {
        return Err("invalid openapi spec: missing openapi/swagger/info/paths section".to_string());
    }
    Ok(doc)
}

fn yaml_key_to_string(key: &serde_yaml::Value) -> String {
    match key {
        serde_yaml::Value::String(s) => s.clone(),
        serde_yaml::Value::Number(n) => n.to_string(),
        serde_yaml::Value::Bool(b) => b.to_string(),
        serde_yaml::Value::Null => "null".to_string(),
        serde_yaml::Value::Tagged(t) => yaml_key_to_string(&t.value),
        other => format!("{other:?}"),
    }
}

fn yaml_to_json_value(v: &serde_yaml::Value) -> Value {
    match v {
        serde_yaml::Value::Null => Value::Null,
        serde_yaml::Value::Bool(b) => Value::Bool(*b),
        serde_yaml::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Number(Number::from(i))
            } else if let Some(u) = n.as_u64() {
                Value::Number(Number::from(u))
            } else if let Some(f) = n.as_f64().and_then(Number::from_f64) {
                Value::Number(f)
            } else {
                Value::String(n.to_string())
            }
        }
        serde_yaml::Value::String(s) => Value::String(s.clone()),
        serde_yaml::Value::Sequence(seq) => Value::Array(seq.iter().map(yaml_to_json_value).collect()),
        serde_yaml::Value::Mapping(map) => {
            let mut out = Map::new();
            // Apply YAML merge keys (`<<`) first so explicit keys take precedence.
            for (k, val) in map {
                if matches!(k, serde_yaml::Value::String(s) if s == "<<") {
                    match val {
                        serde_yaml::Value::Mapping(_) => {
                            if let Value::Object(merged) = yaml_to_json_value(val) {
                                for (mk, mv) in merged {
                                    out.entry(mk).or_insert(mv);
                                }
                            }
                        }
                        serde_yaml::Value::Sequence(items) => {
                            for item in items {
                                if let Value::Object(merged) = yaml_to_json_value(item) {
                                    for (mk, mv) in merged {
                                        out.entry(mk).or_insert(mv);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            for (k, val) in map {
                if matches!(k, serde_yaml::Value::String(s) if s == "<<") {
                    continue;
                }
                out.insert(yaml_key_to_string(k), yaml_to_json_value(val));
            }
            Value::Object(out)
        }
        serde_yaml::Value::Tagged(t) => yaml_to_json_value(&t.value),
    }
}

/// Converts a JSON scalar (String, Number, Bool) into a trimmed non-empty String.
/// Handles YAML scalars like `version: 1.0` or `version: 2` which deserialize as numbers.
fn scalar_to_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let t = s.trim();
            (!t.is_empty()).then(|| t.to_string())
        }
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn extract_description(doc: &Value) -> String {
    scalar_to_string(&doc["info"]["description"])
        .or_else(|| scalar_to_string(&doc["info"]["summary"]))
        .or_else(|| {
            doc["servers"]
                .as_array()
                .and_then(|arr| arr.first())
                .and_then(|s| scalar_to_string(&s["description"]))
        })
        .unwrap_or_default()
}

fn extract_version(doc: &Value) -> String {
    scalar_to_string(&doc["info"]["version"]).unwrap_or_default()
}

fn extract_base_url(doc: &Value) -> String {
    doc["servers"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|s| scalar_to_string(&s["url"]))
        .unwrap_or_else(|| {
            if let Some(host) = scalar_to_string(&doc["host"]) {
                let scheme = doc["schemes"]
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(scalar_to_string)
                    .unwrap_or_else(|| "https".to_string());
                let base_path = scalar_to_string(&doc["basePath"]).unwrap_or_default();
                format!("{scheme}://{host}{base_path}")
            } else {
                "http://localhost:8080".to_string()
            }
        })
        .trim_end_matches('/')
        .to_string()
}

fn count_operations(doc: &Value) -> usize {
    let mut count = 0;
    if let Some(paths) = doc["paths"].as_object() {
        for path_item in paths.values() {
            let Some(ops) = path_item.as_object() else {
                continue;
            };
            for method in ops.keys() {
                if matches!(
                    method.to_ascii_uppercase().as_str(),
                    "GET" | "POST" | "PUT" | "DELETE" | "PATCH"
                ) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Sanitizes an OpenAPI `info.title` into a readable service name (preserving Unicode/Chinese,
/// ASCII letters/digits, `-`, `_`, `.`) while stripping path separators and unsafe characters,
/// clamped to the 50-character `MCPConfig.name` limit.
fn sanitize_service_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.trim().chars() {
        if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.') {
            out.push(ch);
        } else if !out.is_empty() && !out.ends_with('-') && !out.ends_with('_') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches(|c| matches!(c, '-' | '_' | '.'));
    trimmed.chars().take(50).collect()
}

/// Generates a URL-safe ASCII route prefix segment from a service name.
/// For non-ASCII names (e.g. pure Chinese titles), derives a stable short ASCII slug `api-<6hex>`.
pub fn url_safe_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if matches!(ch, '-' | '_') {
            if !slug.is_empty() && !slug.ends_with('-') && !slug.ends_with('_') {
                slug.push(ch);
            }
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let clean = slug.trim_matches(|c| c == '-' || c == '_');
    if !clean.is_empty() {
        return clean.chars().take(48).collect();
    }
    // Stable FNV-1a 24-bit hash for non-ASCII titles so HTTP URL paths stay ASCII-safe.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("api-{:06x}", h & 0xff_ffff)
}

/// Extract OpenAPI 3.0 string `"type"` or OpenAPI 3.1 array `["string", "null"]`.
fn extract_schema_type(schema: &Value) -> Option<String> {
    if let Some(t) = schema["type"].as_str() {
        return Some(t.to_string());
    }
    if let Some(arr) = schema["type"].as_array() {
        for item in arr {
            if let Some(t) = item.as_str()
                && t != "null"
            {
                return Some(t.to_string());
            }
        }
    }
    None
}

/// Expand `allOf` / `oneOf` / `anyOf` + `$ref` into a merged `(properties, required)` view.
fn collect_composed_properties(
    doc: &Value,
    schema_val: &Value,
    props_out: &mut Map<String, Value>,
    req_out: &mut HashSet<String>,
) {
    let schema = resolve_ref(doc, schema_val);
    if let Some(arr) = schema["required"].as_array() {
        for r in arr.iter().filter_map(Value::as_str) {
            req_out.insert(r.to_string());
        }
    }
    if let Some(props) = schema["properties"].as_object() {
        for (k, v) in props {
            props_out.insert(k.clone(), v.clone());
        }
    }
    for combiner in ["allOf", "oneOf", "anyOf"] {
        if let Some(branches) = schema[combiner].as_array() {
            for branch in branches {
                collect_composed_properties(doc, branch, props_out, req_out);
            }
        }
    }
}

fn collect_body_schema(
    doc: &Value,
    schema_val: &Value,
    rb_required: bool,
    position: &str,
    args: &mut Vec<ArgConfig>,
    body_fields: &mut Vec<String>,
) {
    let mut props = Map::new();
    let mut required_fields = HashSet::new();
    collect_composed_properties(doc, schema_val, &mut props, &mut required_fields);

    for (prop_name, prop_raw) in &props {
        // Match `unla/pkg/openapi/converter.go:209-212`: skip response-only fields.
        if prop_name.starts_with("response") || prop_name == "id" || prop_name == "createdAt" {
            continue;
        }
        let prop = resolve_ref(doc, prop_raw);
        let arg_type = extract_schema_type(prop).unwrap_or_else(|| "string".to_string());
        let items = if arg_type == "array" && prop.get("items").is_some() {
            Some(build_nested_items(doc, &prop["items"]))
        } else {
            None
        };
        let default_val = prop["default"]
            .as_str()
            .map(ToOwned::to_owned)
            .or_else(|| (!prop["default"].is_null()).then(|| prop["default"].to_string()))
            .unwrap_or_default();

        args.push(ArgConfig {
            name: prop_name.clone(),
            position: position.to_string(),
            required: rb_required || required_fields.contains(prop_name),
            arg_type,
            description: prop["description"].as_str().unwrap_or("").to_string(),
            default: default_val,
            items,
        });
        if position == "body" {
            body_fields.push(format!("\"{prop_name}\": {{{{ toJSON .Args.{prop_name} }}}}"));
        }
    }
}

fn build_nested_items(doc: &Value, raw_schema: &Value) -> ItemsConfig {
    let s = resolve_ref(doc, raw_schema);
    let schema_type = extract_schema_type(s).unwrap_or_else(|| "string".to_string());
    let enum_vals: Vec<String> = s["enum"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(ToOwned::to_owned).unwrap_or_else(|| v.to_string()))
                .collect()
        })
        .unwrap_or_default();

    let mut composed_props = Map::new();
    let mut composed_req = HashSet::new();
    collect_composed_properties(doc, s, &mut composed_props, &mut composed_req);

    if (schema_type == "object" || !composed_props.is_empty()) && !composed_props.is_empty() {
        let mut properties = BTreeMap::new();
        for (k, v) in &composed_props {
            let p = resolve_ref(doc, v);
            let mut obj = Map::new();
            let pt = extract_schema_type(p).unwrap_or_else(|| "string".to_string());
            obj.insert("type".into(), Value::String(pt.clone()));
            if let Some(desc) = p["description"].as_str() {
                obj.insert("description".into(), Value::String(desc.into()));
            }
            if pt == "object" {
                let nested = build_nested_items(doc, p);
                if let Some(np) = nested.properties
                    && !np.is_empty()
                {
                    let np_map: Map<String, Value> = np.into_iter().collect();
                    obj.insert("properties".into(), Value::Object(np_map));
                }
            } else if pt == "array" && p.get("items").is_some() {
                let nested = build_nested_items(doc, &p["items"]);
                if let Ok(nv) = serde_json::to_value(nested) {
                    obj.insert("items".into(), nv);
                }
            }
            properties.insert(k.clone(), Value::Object(obj));
        }
        let mut required: Vec<String> = composed_req.into_iter().collect();
        required.sort();
        return ItemsConfig {
            item_type: "object".into(),
            enum_values: enum_vals,
            properties: Some(properties),
            items: None,
            required,
        };
    }

    if schema_type == "array" && s.get("items").is_some() {
        let nested = build_nested_items(doc, &s["items"]);
        return ItemsConfig {
            item_type: "array".into(),
            enum_values: enum_vals,
            properties: None,
            items: Some(Box::new(nested)),
            required: Vec::new(),
        };
    }

    ItemsConfig {
        item_type: schema_type,
        enum_values: enum_vals,
        properties: None,
        items: None,
        required: Vec::new(),
    }
}

fn resolve_ref<'a>(doc: &'a Value, val: &'a Value) -> &'a Value {
    if let Some(ref_str) = val["$ref"].as_str()
        && let Some(pointer) = ref_str.strip_prefix('#')
        && let Some(target) = doc.pointer(pointer)
    {
        return target;
    }
    val
}

/// Generates fallback `operationId` matching `unla/pkg/openapi/converter.go:122-129`
/// (e.g. `GET /users/email/{email}` -> `get_users_email_argemail`).
fn build_default_operation_id(method: &str, path: &str) -> String {
    let parts: Vec<String> = path
        .trim_start_matches('/')
        .split('/')
        .filter(|p| !p.is_empty())
        .map(|part| {
            if let Some(inner) = part.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
                format!("arg{}", sanitize_name(inner))
            } else {
                sanitize_name(part)
            }
        })
        .collect();
    if parts.is_empty() {
        method.to_ascii_lowercase()
    } else {
        format!("{}_{}", method.to_ascii_lowercase(), parts.join("_"))
    }
}

fn sanitize_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}
