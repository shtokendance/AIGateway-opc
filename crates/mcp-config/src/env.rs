/// Expands `${VAR:default}` and `${VAR}` placeholders using the supplied lookup function.
pub fn expand_env_with<F>(input: &str, lookup: F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    let mut out = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find('}') else {
            // Unterminated `${`: keep the remainder verbatim.
            out.push_str(&rest[start..]);
            return out;
        };
        let expr = &after_open[..end];
        if let Some((var, default)) = expr.split_once(':') {
            match lookup(var) {
                Some(v) if !v.is_empty() => out.push_str(&v),
                _ => out.push_str(default),
            }
        } else if let Some(v) = lookup(expr) {
            out.push_str(&v);
        }
        rest = &after_open[end + 1..];
    }

    out.push_str(rest);
    out
}

use std::collections::HashMap;
use std::path::Path;

/// Parses a `.env` file (`KEY=VALUE`, ignoring blank lines and `#` comments, stripping optional quotes).
pub fn parse_dotenv(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").map(str::trim).unwrap_or(trimmed);
        let Some((k, v)) = body.split_once('=') else {
            continue;
        };
        let key = k.trim();
        if key.is_empty() {
            continue;
        }
        let val = v.trim();
        let unquoted = if (val.starts_with('"') && val.ends_with('"') && val.len() >= 2)
            || (val.starts_with('\'') && val.ends_with('\'') && val.len() >= 2)
        {
            &val[1..val.len() - 1]
        } else {
            val
        };
        map.insert(key.to_string(), unquoted.to_string());
    }
    map
}

/// Reads `.env` from the current working directory if present (matching Unla's `godotenv.Load()`).
pub fn load_dotenv_map() -> HashMap<String, String> {
    let p = Path::new(".env");
    if p.is_file()
        && let Ok(raw) = std::fs::read_to_string(p)
    {
        return parse_dotenv(&raw);
    }
    HashMap::new()
}

/// Expands `${VAR:default}` and `${VAR}` placeholders using `std::env::var` with `.env` fallback.
pub fn expand_env(input: &str) -> String {
    let dotenv = load_dotenv_map();
    expand_env_with(input, |k| {
        std::env::var(k).ok().or_else(|| dotenv.get(k).cloned())
    })
}
