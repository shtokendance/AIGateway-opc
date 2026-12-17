use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::{DateTime, TimeZone, Utc};
use regex_lite::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::context::TemplateContext;
use crate::error::TemplateError;

pub fn is_truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub fn value_to_string(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

pub fn lookup_path(root: &Value, path: &[String]) -> Value {
    let mut cur = root;
    for seg in path {
        match cur {
            Value::Object(map) => match map.get(seg) {
                Some(next) => cur = next,
                None => {
                    // Fallback: case-insensitive match for canonicalized header names / flexible lookup
                    let found = map
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(seg))
                        .map(|(_, v)| v);
                    match found {
                        Some(next) => cur = next,
                        None => return Value::Null,
                    }
                }
            },
            Value::Array(arr) => {
                let Ok(idx) = seg.parse::<usize>() else {
                    return Value::Null;
                };
                match arr.get(idx) {
                    Some(next) => cur = next,
                    None => return Value::Null,
                }
            }
            _ => return Value::Null,
        }
    }
    cur.clone()
}

pub fn call_function(name: &str, args: &[Value], ctx: &TemplateContext) -> Result<Value, TemplateError> {
    match name {
        "env" => {
            let key = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String((ctx.env_lookup)(&key).unwrap_or_default()))
        }
        "fromJSON" | "fromJson" => match args.first() {
            Some(Value::Array(a)) => Ok(Value::Array(a.clone())),
            Some(Value::Object(o)) => Ok(Value::Object(o.clone())),
            Some(v) => {
                let raw = value_to_string(v);
                Ok(serde_json::from_str(&raw).unwrap_or(Value::Null))
            }
            None => Ok(Value::Null),
        },
        "mustFromJson" | "mustFromJSON" => match args.first() {
            Some(Value::Array(a)) => Ok(Value::Array(a.clone())),
            Some(Value::Object(o)) => Ok(Value::Object(o.clone())),
            Some(v) => {
                let raw = value_to_string(v);
                serde_json::from_str(&raw).map_err(|e| TemplateError::Eval(format!("mustFromJson: {e}")))
            }
            None => Err(TemplateError::Eval("mustFromJson requires an argument".into())),
        },
        "toJSON" | "toJson" | "mustToJson" | "mustToJSON" => {
            let val = args.first().cloned().unwrap_or(Value::Null);
            let s = serde_json::to_string(&val).map_err(|e| TemplateError::Eval(e.to_string()))?;
            Ok(Value::String(s))
        }
        "toPrettyJson" | "toPrettyJSON" => {
            let val = args.first().cloned().unwrap_or(Value::Null);
            let s = serde_json::to_string_pretty(&val).map_err(|e| TemplateError::Eval(e.to_string()))?;
            Ok(Value::String(s))
        }
        "safeGet" => {
            let path = args.first().map(value_to_string).unwrap_or_default();
            let data = args.get(1).unwrap_or(&Value::Null);
            let segs: Vec<String> = path.split('.').map(ToOwned::to_owned).collect();
            Ok(lookup_path(data, &segs))
        }
        "safeGetOr" => {
            let path = args.first().map(value_to_string).unwrap_or_default();
            let data = args.get(1).unwrap_or(&Value::Null);
            let def = args.get(2).cloned().unwrap_or(Value::Null);
            let segs: Vec<String> = path.split('.').map(ToOwned::to_owned).collect();
            let res = lookup_path(data, &segs);
            Ok(if res.is_null() { def } else { res })
        }
        "default" => {
            // In sprig: default <default_val> <given_val>
            let def = args.first().cloned().unwrap_or(Value::Null);
            let given = args.get(1).unwrap_or(&Value::Null);
            Ok(if is_truthy(given) { given.clone() } else { def })
        }
        "empty" => Ok(Value::Bool(!args.first().is_some_and(is_truthy))),
        "coalesce" => {
            for a in args {
                if is_truthy(a) {
                    return Ok(a.clone());
                }
            }
            Ok(Value::Null)
        }
        "ternary" => {
            // sprig: ternary <trueVal> <falseVal> <cond>
            let t_val = args.first().cloned().unwrap_or(Value::Null);
            let f_val = args.get(1).cloned().unwrap_or(Value::Null);
            let cond = args.get(2).is_some_and(is_truthy);
            Ok(if cond { t_val } else { f_val })
        }
        "print" => {
            let parts: Vec<String> = args.iter().map(value_to_string).collect();
            Ok(Value::String(parts.join("")))
        }
        "println" => {
            let parts: Vec<String> = args.iter().map(value_to_string).collect();
            let mut s = parts.join(" ");
            s.push('\n');
            Ok(Value::String(s))
        }
        "printf" => {
            let fmt = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String(format_printf(&fmt, args.get(1..).unwrap_or(&[]))))
        }
        "quote" => {
            let out: Vec<String> = args
                .iter()
                .map(|a| serde_json::to_string(&value_to_string(a)).unwrap_or_else(|_| "\"\"".into()))
                .collect();
            Ok(Value::String(out.join(" ")))
        }
        "squote" => {
            let out: Vec<String> = args.iter().map(|a| format!("'{}'", value_to_string(a))).collect();
            Ok(Value::String(out.join(" ")))
        }
        "toString" => Ok(Value::String(
            args.first().map(value_to_string).unwrap_or_default(),
        )),
        "int" | "int64" | "atoi" => {
            let n = args.first().and_then(to_i64).unwrap_or(0);
            Ok(Value::Number(n.into()))
        }
        "float64" => {
            let f = args.first().and_then(to_f64_loose).unwrap_or(0.0);
            Ok(num_to_val(f))
        }
        "trim" => Ok(Value::String(
            args.first()
                .map(value_to_string)
                .unwrap_or_default()
                .trim()
                .to_string(),
        )),
        "trimAll" => {
            let cutset = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            let chars: Vec<char> = cutset.chars().collect();
            Ok(Value::String(s.trim_matches(chars.as_slice()).to_string()))
        }
        "trimPrefix" => {
            let prefix = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::String(s.strip_prefix(&prefix).unwrap_or(&s).to_string()))
        }
        "trimSuffix" => {
            let suffix = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::String(s.strip_suffix(&suffix).unwrap_or(&s).to_string()))
        }
        "upper" => Ok(Value::String(
            args.first()
                .map(value_to_string)
                .unwrap_or_default()
                .to_uppercase(),
        )),
        "lower" => Ok(Value::String(
            args.first()
                .map(value_to_string)
                .unwrap_or_default()
                .to_lowercase(),
        )),
        "title" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            let mut out = String::with_capacity(s.len());
            let mut new_word = true;
            for ch in s.chars() {
                if ch.is_whitespace() {
                    new_word = true;
                    out.push(ch);
                } else if new_word {
                    out.extend(ch.to_uppercase());
                    new_word = false;
                } else {
                    out.push(ch);
                }
            }
            Ok(Value::String(out))
        }
        "untitle" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            let mut out = String::with_capacity(s.len());
            let mut new_word = true;
            for ch in s.chars() {
                if ch.is_whitespace() {
                    new_word = true;
                    out.push(ch);
                } else if new_word {
                    out.extend(ch.to_lowercase());
                    new_word = false;
                } else {
                    out.push(ch);
                }
            }
            Ok(Value::String(out))
        }
        "cat" => {
            let parts: Vec<String> = args
                .iter()
                .filter(|v| !v.is_null())
                .map(|v| value_to_string(v).trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            Ok(Value::String(parts.join(" ")))
        }
        "substr" => {
            // sprig: substr <start> <end> <string>
            let start = args.first().and_then(to_i64).unwrap_or(0);
            let end = args.get(1).and_then(to_i64).unwrap_or(-1);
            let s = args.get(2).map(value_to_string).unwrap_or_default();
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i64;
            let s_idx = if start < 0 { 0 } else { start.min(len) } as usize;
            let e_idx = if end < 0 || end > len { len } else { end } as usize;
            if s_idx >= e_idx {
                Ok(Value::String(String::new()))
            } else {
                Ok(Value::String(chars[s_idx..e_idx].iter().collect()))
            }
        }
        "trunc" => {
            // sprig: trunc <count> <string>
            let count = args.first().and_then(to_i64).unwrap_or(0);
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            let chars: Vec<char> = s.chars().collect();
            if count < 0 {
                let take = (-count) as usize;
                let start = chars.len().saturating_sub(take);
                Ok(Value::String(chars[start..].iter().collect()))
            } else {
                let take = (count as usize).min(chars.len());
                Ok(Value::String(chars[..take].iter().collect()))
            }
        }
        "repeat" => {
            let count = args.first().and_then(to_i64).unwrap_or(0).max(0) as usize;
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::String(s.repeat(count)))
        }
        "nospace" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String(s.chars().filter(|c| !c.is_whitespace()).collect()))
        }
        "indent" => {
            let spaces = args.first().and_then(to_i64).unwrap_or(0).max(0) as usize;
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            let pad = " ".repeat(spaces);
            let out = s
                .split('\n')
                .map(|line| format!("{pad}{line}"))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Value::String(out))
        }
        "nindent" => {
            let spaces = args.first().and_then(to_i64).unwrap_or(0).max(0) as usize;
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            let pad = " ".repeat(spaces);
            let out = s
                .split('\n')
                .map(|line| format!("{pad}{line}"))
                .collect::<Vec<_>>()
                .join("\n");
            Ok(Value::String(format!("\n{out}")))
        }
        "replace" => {
            // sprig: replace <old> <new> <src>
            let old = args.first().map(value_to_string).unwrap_or_default();
            let new = args.get(1).map(value_to_string).unwrap_or_default();
            let src = args.get(2).map(value_to_string).unwrap_or_default();
            Ok(Value::String(src.replace(&old, &new)))
        }
        "contains" => {
            // sprig: contains <substr> <str>
            let sub = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::Bool(s.contains(&sub)))
        }
        "hasPrefix" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::Bool(s.starts_with(&p)))
        }
        "hasSuffix" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::Bool(s.ends_with(&p)))
        }
        "split" => {
            let sep = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            let mut map = Map::new();
            for (i, part) in s.split(&sep).enumerate() {
                map.insert(format!("_{i}"), Value::String(part.to_string()));
            }
            Ok(Value::Object(map))
        }
        "splitList" => {
            let sep = args.first().map(value_to_string).unwrap_or_default();
            let s = args.get(1).map(value_to_string).unwrap_or_default();
            Ok(Value::Array(
                s.split(&sep).map(|p| Value::String(p.to_string())).collect(),
            ))
        }
        "join" => {
            let sep = args.first().map(value_to_string).unwrap_or_default();
            let items = match args.get(1) {
                Some(Value::Array(arr)) => arr.iter().map(value_to_string).collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            Ok(Value::String(items.join(&sep)))
        }
        "list" | "tuple" => Ok(Value::Array(args.to_vec())),
        "append" => {
            let mut arr = match args.first() {
                Some(Value::Array(a)) => a.clone(),
                _ => Vec::new(),
            };
            if let Some(v) = args.get(1) {
                arr.push(v.clone());
            }
            Ok(Value::Array(arr))
        }
        "prepend" => {
            let mut arr = match args.first() {
                Some(Value::Array(a)) => a.clone(),
                _ => Vec::new(),
            };
            if let Some(v) = args.get(1) {
                arr.insert(0, v.clone());
            }
            Ok(Value::Array(arr))
        }
        "first" => match args.first() {
            Some(Value::Array(a)) => Ok(a.first().cloned().unwrap_or(Value::Null)),
            _ => Ok(Value::Null),
        },
        "last" => match args.first() {
            Some(Value::Array(a)) => Ok(a.last().cloned().unwrap_or(Value::Null)),
            _ => Ok(Value::Null),
        },
        "rest" => match args.first() {
            Some(Value::Array(a)) if !a.is_empty() => Ok(Value::Array(a[1..].to_vec())),
            _ => Ok(Value::Array(Vec::new())),
        },
        "initial" => match args.first() {
            Some(Value::Array(a)) if !a.is_empty() => Ok(Value::Array(a[..a.len() - 1].to_vec())),
            _ => Ok(Value::Array(Vec::new())),
        },
        "reverse" => match args.first() {
            Some(Value::Array(a)) => {
                let mut r = a.clone();
                r.reverse();
                Ok(Value::Array(r))
            }
            _ => Ok(Value::Array(Vec::new())),
        },
        "uniq" => match args.first() {
            Some(Value::Array(a)) => {
                let mut out = Vec::new();
                for item in a {
                    if !out.contains(item) {
                        out.push(item.clone());
                    }
                }
                Ok(Value::Array(out))
            }
            _ => Ok(Value::Array(Vec::new())),
        },
        "compact" => match args.first() {
            Some(Value::Array(a)) => Ok(Value::Array(a.iter().filter(|v| is_truthy(v)).cloned().collect())),
            _ => Ok(Value::Array(Vec::new())),
        },
        "has" => {
            let needle = args.first().unwrap_or(&Value::Null);
            let found = match args.get(1) {
                Some(Value::Array(a)) => a.iter().any(|x| values_eq(x, needle)),
                _ => false,
            };
            Ok(Value::Bool(found))
        }
        "slice" => match args.first() {
            Some(Value::Array(a)) => {
                let start = args.get(1).and_then(to_i64).unwrap_or(0).max(0) as usize;
                let end = args
                    .get(2)
                    .and_then(to_i64)
                    .map(|e| e.max(0) as usize)
                    .unwrap_or(a.len())
                    .min(a.len());
                if start >= end {
                    Ok(Value::Array(Vec::new()))
                } else {
                    Ok(Value::Array(a[start..end].to_vec()))
                }
            }
            Some(Value::String(s)) => {
                let chars: Vec<char> = s.chars().collect();
                let start = args.get(1).and_then(to_i64).unwrap_or(0).max(0) as usize;
                let end = args
                    .get(2)
                    .and_then(to_i64)
                    .map(|e| e.max(0) as usize)
                    .unwrap_or(chars.len())
                    .min(chars.len());
                if start >= end {
                    Ok(Value::String(String::new()))
                } else {
                    Ok(Value::String(chars[start..end].iter().collect()))
                }
            }
            _ => Ok(Value::Null),
        },
        "dict" => {
            let mut map = Map::new();
            let mut i = 0;
            while i < args.len() {
                let k = value_to_string(&args[i]);
                let v = args.get(i + 1).cloned().unwrap_or(Value::Null);
                map.insert(k, v);
                i += 2;
            }
            Ok(Value::Object(map))
        }
        "get" => {
            let key = args.get(1).map(value_to_string).unwrap_or_default();
            match args.first() {
                Some(Value::Object(m)) => Ok(m.get(&key).cloned().unwrap_or(Value::Null)),
                _ => Ok(Value::Null),
            }
        }
        "set" => {
            let mut map = match args.first() {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let key = args.get(1).map(value_to_string).unwrap_or_default();
            let val = args.get(2).cloned().unwrap_or(Value::Null);
            map.insert(key, val);
            Ok(Value::Object(map))
        }
        "unset" => {
            let mut map = match args.first() {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            let key = args.get(1).map(value_to_string).unwrap_or_default();
            map.remove(&key);
            Ok(Value::Object(map))
        }
        "hasKey" => {
            let key = args.get(1).map(value_to_string).unwrap_or_default();
            let has = match args.first() {
                Some(Value::Object(m)) => m.contains_key(&key),
                _ => false,
            };
            Ok(Value::Bool(has))
        }
        "keys" => {
            let mut keys = Vec::new();
            for a in args {
                if let Value::Object(m) = a {
                    for k in m.keys() {
                        keys.push(Value::String(k.clone()));
                    }
                }
            }
            Ok(Value::Array(keys))
        }
        "values" => match args.first() {
            Some(Value::Object(m)) => Ok(Value::Array(m.values().cloned().collect())),
            _ => Ok(Value::Array(Vec::new())),
        },
        "merge" => {
            let mut dst = match args.first() {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            for src in args.iter().skip(1) {
                if let Value::Object(m) = src {
                    for (k, v) in m {
                        dst.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
            Ok(Value::Object(dst))
        }
        "b64enc" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String(STANDARD.encode(s.as_bytes())))
        }
        "b64dec" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            let bytes = STANDARD
                .decode(s.as_bytes())
                .map_err(|e| TemplateError::Eval(format!("b64dec: {e}")))?;
            let out =
                String::from_utf8(bytes).map_err(|e| TemplateError::Eval(format!("b64dec utf8: {e}")))?;
            Ok(Value::String(out))
        }
        "urlquery" => {
            let s = args.first().map(value_to_string).unwrap_or_default();
            let encoded: String = url::form_urlencoded::byte_serialize(s.as_bytes()).collect();
            Ok(Value::String(encoded))
        }
        "uuidv4" => Ok(Value::String(Uuid::new_v4().to_string())),
        "now" => Ok(Value::String(Utc::now().to_rfc3339())),
        "unixEpoch" => {
            let ts = match args.first() {
                Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
                    .map(|dt| dt.timestamp())
                    .unwrap_or_else(|_| Utc::now().timestamp()),
                _ => Utc::now().timestamp(),
            };
            Ok(Value::String(ts.to_string()))
        }
        "date" => {
            // sprig: date <goLayout> <time>
            let layout = args.first().map(value_to_string).unwrap_or_default();
            let dt = match args.get(1) {
                Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
                    .map(|d| d.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now()),
                _ => Utc::now(),
            };
            let chrono_fmt = go_layout_to_chrono(&layout);
            Ok(Value::String(dt.format(&chrono_fmt).to_string()))
        }
        "len" => {
            let n = match args.first() {
                Some(Value::String(s)) => s.len(),
                Some(Value::Array(a)) => a.len(),
                Some(Value::Object(o)) => o.len(),
                _ => 0,
            };
            Ok(Value::Number((n as u64).into()))
        }
        "index" => {
            let mut cur = args.first().cloned().unwrap_or(Value::Null);
            for key in &args[1..] {
                cur = match (&cur, key) {
                    (Value::Object(m), _) => m.get(&value_to_string(key)).cloned().unwrap_or(Value::Null),
                    (Value::Array(a), Value::Number(n)) => n
                        .as_u64()
                        .and_then(|i| a.get(i as usize))
                        .cloned()
                        .unwrap_or(Value::Null),
                    _ => Value::Null,
                };
            }
            Ok(cur)
        }
        "eq" => Ok(Value::Bool(
            args.len() >= 2 && args[1..].iter().any(|a| values_eq(&args[0], a)),
        )),
        "ne" => Ok(Value::Bool(args.len() >= 2 && !values_eq(&args[0], &args[1]))),
        "lt" => Ok(Value::Bool(cmp_nums(args) == Some(std::cmp::Ordering::Less))),
        "le" => Ok(Value::Bool(matches!(
            cmp_nums(args),
            Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
        ))),
        "gt" => Ok(Value::Bool(cmp_nums(args) == Some(std::cmp::Ordering::Greater))),
        "ge" => Ok(Value::Bool(matches!(
            cmp_nums(args),
            Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Equal)
        ))),
        "and" => {
            let mut last = Value::Bool(true);
            for a in args {
                last = a.clone();
                if !is_truthy(a) {
                    return Ok(last);
                }
            }
            Ok(last)
        }
        "or" => {
            let mut last = Value::Bool(false);
            for a in args {
                last = a.clone();
                if is_truthy(a) {
                    return Ok(last);
                }
            }
            Ok(last)
        }
        "not" => Ok(Value::Bool(!args.first().is_some_and(is_truthy))),
        "add" => numeric_fold(args, 0.0, |a, b| a + b),
        "add1" => {
            let a = args.first().and_then(to_f64_loose).unwrap_or(0.0);
            Ok(num_to_val(a + 1.0))
        }
        "sub" => {
            let a = args.first().and_then(to_f64_loose).unwrap_or(0.0);
            let b = args.get(1).and_then(to_f64_loose).unwrap_or(0.0);
            Ok(num_to_val(a - b))
        }
        "mul" => numeric_fold(args, 1.0, |a, b| a * b),
        "div" => {
            let a = args.first().and_then(to_f64_loose).unwrap_or(0.0);
            let b = args.get(1).and_then(to_f64_loose).unwrap_or(1.0);
            if b == 0.0 {
                return Err(TemplateError::Eval("division by zero".into()));
            }
            Ok(num_to_val(a / b))
        }
        "mod" => {
            let a = args.first().and_then(to_i64).unwrap_or(0);
            let b = args.get(1).and_then(to_i64).unwrap_or(1);
            if b == 0 {
                return Err(TemplateError::Eval("modulo by zero".into()));
            }
            Ok(Value::Number((a % b).into()))
        }
        "max" => {
            let m = args
                .iter()
                .filter_map(to_f64_loose)
                .fold(f64::NEG_INFINITY, f64::max);
            Ok(if m.is_finite() {
                num_to_val(m)
            } else {
                Value::Number(0.into())
            })
        }
        "min" => {
            let m = args.iter().filter_map(to_f64_loose).fold(f64::INFINITY, f64::min);
            Ok(if m.is_finite() {
                num_to_val(m)
            } else {
                Value::Number(0.into())
            })
        }
        "typeOf" | "kindOf" => {
            let k = match args.first() {
                None | Some(Value::Null) => "invalid",
                Some(Value::Bool(_)) => "bool",
                Some(Value::Number(n)) if n.is_i64() || n.is_u64() => "int64",
                Some(Value::Number(_)) => "float64",
                Some(Value::String(_)) => "string",
                Some(Value::Array(_)) => "slice",
                Some(Value::Object(_)) => "map",
            };
            Ok(Value::String(k.to_string()))
        }
        "kindIs" | "typeIs" => {
            let expected = args.first().map(value_to_string).unwrap_or_default();
            let actual = match args.get(1) {
                None | Some(Value::Null) => "invalid",
                Some(Value::Bool(_)) => "bool",
                Some(Value::Number(n)) if n.is_i64() || n.is_u64() => "int",
                Some(Value::Number(_)) => "float64",
                Some(Value::String(_)) => "string",
                Some(Value::Array(_)) => "slice",
                Some(Value::Object(_)) => "map",
            };
            let matches = expected == actual
                || (actual == "int" && matches!(expected.as_str(), "int64" | "float64" | "number"))
                || (actual == "float64" && matches!(expected.as_str(), "float" | "number"));
            Ok(Value::Bool(matches))
        }
        "regexMatch" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let re = Regex::new(&pattern).map_err(|e| TemplateError::Eval(format!("regexMatch: {e}")))?;
            Ok(Value::Bool(re.is_match(&input)))
        }
        "regexFind" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let re = Regex::new(&pattern).map_err(|e| TemplateError::Eval(format!("regexFind: {e}")))?;
            Ok(Value::String(
                re.find(&input)
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_default(),
            ))
        }
        "regexFindAll" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let limit = args.get(2).and_then(to_i64).unwrap_or(-1);
            let re = Regex::new(&pattern).map_err(|e| TemplateError::Eval(format!("regexFindAll: {e}")))?;
            let iter = re
                .find_iter(&input)
                .map(|m| Value::String(m.as_str().to_string()));
            let out: Vec<Value> = if limit < 0 {
                iter.collect()
            } else {
                iter.take(limit as usize).collect()
            };
            Ok(Value::Array(out))
        }
        "regexReplaceAll" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let repl = args.get(2).map(value_to_string).unwrap_or_default();
            let re =
                Regex::new(&pattern).map_err(|e| TemplateError::Eval(format!("regexReplaceAll: {e}")))?;
            Ok(Value::String(re.replace_all(&input, repl.as_str()).into_owned()))
        }
        "regexReplaceAllLiteral" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let repl = args.get(2).map(value_to_string).unwrap_or_default();
            let re = Regex::new(&pattern)
                .map_err(|e| TemplateError::Eval(format!("regexReplaceAllLiteral: {e}")))?;
            Ok(Value::String(
                re.replace_all(&input, regex_lite::NoExpand(repl.as_str()))
                    .into_owned(),
            ))
        }
        "regexSplit" => {
            let pattern = args.first().map(value_to_string).unwrap_or_default();
            let input = args.get(1).map(value_to_string).unwrap_or_default();
            let limit = args.get(2).and_then(to_i64).unwrap_or(-1);
            let re = Regex::new(&pattern).map_err(|e| TemplateError::Eval(format!("regexSplit: {e}")))?;
            let out: Vec<Value> = if limit < 0 {
                re.split(&input).map(|s| Value::String(s.to_string())).collect()
            } else {
                re.splitn(&input, limit as usize)
                    .map(|s| Value::String(s.to_string()))
                    .collect()
            };
            Ok(Value::Array(out))
        }
        "sha256sum" => {
            let input = args.first().map(value_to_string).unwrap_or_default();
            let digest = Sha256::digest(input.as_bytes());
            let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            Ok(Value::String(hex))
        }
        "toRawJson" => {
            let val = args.first().unwrap_or(&Value::Null);
            let s = serde_json::to_string(val).map_err(|e| TemplateError::Eval(e.to_string()))?;
            Ok(Value::String(s))
        }
        "mustToPrettyJson" => {
            let val = args.first().unwrap_or(&Value::Null);
            let s = serde_json::to_string_pretty(val).map_err(|e| TemplateError::Eval(e.to_string()))?;
            Ok(Value::String(s))
        }
        "base" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            let trimmed = p.trim_end_matches('/');
            let name = if trimmed.is_empty() {
                if p.starts_with('/') { "/" } else { "." }
            } else {
                trimmed.rsplit('/').next().unwrap_or(trimmed)
            };
            Ok(Value::String(name.to_string()))
        }
        "dir" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            let trimmed = p.trim_end_matches('/');
            let dir = match trimmed.rfind('/') {
                None => ".",
                Some(0) => "/",
                Some(idx) => &trimmed[..idx],
            };
            Ok(Value::String(dir.to_string()))
        }
        "ext" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            let base = p.rsplit('/').next().unwrap_or(&p);
            let ext = match base.rfind('.') {
                Some(idx) if idx > 0 => &base[idx..],
                _ => "",
            };
            Ok(Value::String(ext.to_string()))
        }
        "clean" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String(clean_posix_path(&p)))
        }
        "isAbs" => {
            let p = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::Bool(p.starts_with('/')))
        }
        "htmlDate" => {
            let dt = args.first().and_then(parse_datetime_arg).unwrap_or_else(Utc::now);
            Ok(Value::String(dt.format("%Y-%m-%d").to_string()))
        }
        "randAlphaNum" | "randAlpha" | "randNumeric" | "randAscii" => {
            let count = args.first().and_then(to_i64).unwrap_or(0).max(0) as usize;
            let alphabet: &[u8] = match name {
                "randAlpha" => b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ",
                "randNumeric" => b"0123456789",
                "randAscii" => {
                    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_=+"
                }
                _ => b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789",
            };
            let mut out = String::with_capacity(count);
            while out.len() < count {
                for b in Uuid::new_v4().as_bytes() {
                    if out.len() == count {
                        break;
                    }
                    out.push(alphabet[(*b as usize) % alphabet.len()] as char);
                }
            }
            Ok(Value::String(out))
        }
        "b32enc" => {
            let input = args.first().map(value_to_string).unwrap_or_default();
            Ok(Value::String(base32_encode(input.as_bytes())))
        }
        "b32dec" => {
            let input = args.first().map(value_to_string).unwrap_or_default();
            let decoded = base32_decode(&input).unwrap_or_default();
            Ok(Value::String(String::from_utf8_lossy(&decoded).into_owned()))
        }
        other => Err(TemplateError::Eval(format!(
            "unknown template function '{other}'"
        ))),
    }
}

fn clean_posix_path(path: &str) -> String {
    if path.is_empty() {
        return ".".to_string();
    }
    let abs = path.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(top) = stack.last()
                    && *top != ".."
                {
                    stack.pop();
                } else if !abs {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    if abs {
        format!("/{}", stack.join("/"))
    } else if stack.is_empty() {
        ".".to_string()
    } else {
        stack.join("/")
    }
}

fn parse_datetime_arg(v: &Value) -> Option<DateTime<Utc>> {
    match v {
        Value::Number(n) => n.as_i64().and_then(|ts| Utc.timestamp_opt(ts, 0).single()),
        Value::String(s) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.with_timezone(&Utc))
            .or_else(|| {
                s.parse::<i64>()
                    .ok()
                    .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
            }),
        _ => None,
    }
}

fn base32_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for &b in data {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buf >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (5 - bits)) & 0x1f) as usize] as char);
    }
    while !out.len().is_multiple_of(8) {
        out.push('=');
    }
    out
}

fn base32_decode(input: &str) -> Result<Vec<u8>, ()> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for ch in input.trim().bytes() {
        if ch == b'=' {
            break;
        }
        let val = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a',
            b'2'..=b'7' => ch - b'2' + 26,
            _ => return Err(()),
        };
        buf = (buf << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Ok(out)
}

fn format_printf(fmt: &str, args: &[Value]) -> String {
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut arg_idx = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && chars[i + 1] == '%' {
            out.push('%');
            i += 2;
            continue;
        }
        i += 1;
        // Parse optional flags (+, -, #, 0, space), width, precision
        let mut precision: Option<usize> = None;
        while i < chars.len() && matches!(chars[i], '+' | '-' | '#' | '0' | ' ') {
            i += 1;
        }
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            let p_start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let p_str: String = chars[p_start..i].iter().collect();
            precision = p_str.parse::<usize>().ok();
        }
        if i >= chars.len() {
            break;
        }
        let verb = chars[i];
        i += 1;
        let val = args.get(arg_idx).unwrap_or(&Value::Null);
        arg_idx += 1;
        match verb {
            's' | 'v' => out.push_str(&value_to_string(val)),
            'q' => {
                out.push_str(&serde_json::to_string(&value_to_string(val)).unwrap_or_else(|_| "\"\"".into()))
            }
            'd' | 'i' => out.push_str(&to_i64(val).unwrap_or(0).to_string()),
            'x' => out.push_str(&format!("{:x}", to_i64(val).unwrap_or(0))),
            'X' => out.push_str(&format!("{:X}", to_i64(val).unwrap_or(0))),
            'f' | 'g' | 'G' => {
                let f = to_f64_loose(val).unwrap_or(0.0);
                if let Some(p) = precision {
                    out.push_str(&format!("{f:.p$}"));
                } else {
                    out.push_str(&format!("{f}"));
                }
            }
            't' => out.push_str(if is_truthy(val) { "true" } else { "false" }),
            _ => {
                out.push('%');
                out.push(verb);
            }
        }
    }
    out
}

fn go_layout_to_chrono(layout: &str) -> String {
    layout
        .replace("2006", "%Y")
        .replace("06", "%y")
        .replace("01", "%m")
        .replace("02", "%d")
        .replace("15", "%H")
        .replace("04", "%M")
        .replace("05", "%S")
        .replace("Z07:00", "%:z")
}

fn values_eq(a: &Value, b: &Value) -> bool {
    match (as_f64(a), as_f64(b)) {
        (Some(x), Some(y)) => (x - y).abs() < f64::EPSILON,
        _ => a == b,
    }
}

fn cmp_nums(args: &[Value]) -> Option<std::cmp::Ordering> {
    let a = args.first().and_then(to_f64_loose)?;
    let b = args.get(1).and_then(to_f64_loose)?;
    a.partial_cmp(&b)
}

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn to_f64_loose(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn to_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn numeric_fold<F>(args: &[Value], init: f64, f: F) -> Result<Value, TemplateError>
where
    F: Fn(f64, f64) -> f64,
{
    let mut acc = init;
    for a in args {
        if let Some(n) = to_f64_loose(a) {
            acc = f(acc, n);
        }
    }
    Ok(num_to_val(acc))
}

fn num_to_val(v: f64) -> Value {
    if v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
        Value::Number((v as i64).into())
    } else {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }
}
