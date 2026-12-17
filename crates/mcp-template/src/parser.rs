use serde_json::Value;

use crate::error::TemplateError;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Text(String),
    Action(Pipeline),
    If {
        branches: Vec<(Pipeline, Vec<Node>)>,
        else_branch: Vec<Node>,
    },
    Range {
        key_var: Option<String>,
        val_var: Option<String>,
        pipeline: Pipeline,
        body: Vec<Node>,
        else_branch: Vec<Node>,
    },
    With {
        pipeline: Pipeline,
        body: Vec<Node>,
        else_branch: Vec<Node>,
    },
    Define {
        name: String,
        body: Vec<Node>,
    },
    Template {
        name: String,
        pipeline: Option<Pipeline>,
    },
    Block {
        name: String,
        pipeline: Pipeline,
        body: Vec<Node>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub assign_var: Option<String>,
    pub cmds: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub items: Vec<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(Value),
    DotPath(Vec<String>),
    VarPath(String, Vec<String>),
    Ident(String),
    Paren(Pipeline, Vec<String>),
}

pub fn parse(input: &str) -> Result<Vec<Node>, TemplateError> {
    let tokens = tokenize(input)?;
    let mut pos = 0;
    let (nodes, stop) = parse_block(&tokens, &mut pos, false)?;
    if stop.is_some() {
        return Err(TemplateError::Parse(
            "unexpected {{else}} or {{end}} at top level".into(),
        ));
    }
    Ok(nodes)
}

#[derive(Debug, Clone)]
enum RawToken {
    Text(String),
    Action(String),
}

fn tokenize(input: &str) -> Result<Vec<RawToken>, TemplateError> {
    let mut tokens = Vec::new();
    let mut rest = input;
    let mut trim_next_left = false;

    while let Some(start) = rest.find("{{") {
        let mut text = &rest[..start];
        if trim_next_left {
            text = text.trim_start();
            trim_next_left = false;
        }

        let after_open = &rest[start + 2..];
        let (trim_prev_right, after_trim) = if let Some(s) = after_open
            .strip_prefix('-')
            .filter(|s| s.starts_with(char::is_whitespace))
        {
            (true, s)
        } else {
            (false, after_open)
        };

        if trim_prev_right {
            text = text.trim_end();
        }
        if !text.is_empty() {
            tokens.push(RawToken::Text(text.to_string()));
        }

        let end =
            find_action_end(after_trim).ok_or_else(|| TemplateError::Parse("unclosed '{{' action".into()))?;
        let mut action = &after_trim[..end];
        if let Some(stripped) = action
            .strip_suffix('-')
            .filter(|s| s.ends_with(char::is_whitespace))
        {
            trim_next_left = true;
            action = stripped;
        }
        let trimmed = action.trim();
        if !(trimmed.starts_with("/*") && trimmed.ends_with("*/")) && !trimmed.is_empty() {
            tokens.push(RawToken::Action(trimmed.to_string()));
        }
        rest = &after_trim[end + 2..];
    }

    let tail = if trim_next_left { rest.trim_start() } else { rest };
    if !tail.is_empty() {
        tokens.push(RawToken::Text(tail.to_string()));
    }
    Ok(tokens)
}

fn find_action_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut in_dq = false;
    let mut in_bt = false;
    while i < bytes.len() {
        if !in_bt && bytes[i] == b'"' {
            let escaped = i > 0 && bytes[i - 1] == b'\\';
            if !escaped {
                in_dq = !in_dq;
            }
        } else if !in_dq && bytes[i] == b'`' {
            in_bt = !in_bt;
        } else if !in_dq && !in_bt && bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            return Some(i);
        }
        i += 1;
    }
    None
}

enum StopKind {
    End,
    Else,
    ElseIf(String),
}

fn parse_block(
    tokens: &[RawToken],
    pos: &mut usize,
    inside_block: bool,
) -> Result<(Vec<Node>, Option<StopKind>), TemplateError> {
    let mut nodes = Vec::new();
    while *pos < tokens.len() {
        match &tokens[*pos] {
            RawToken::Text(t) => {
                nodes.push(Node::Text(t.clone()));
                *pos += 1;
            }
            RawToken::Action(act) => {
                if act == "end" {
                    if !inside_block {
                        return Err(TemplateError::Parse("unexpected {{end}}".into()));
                    }
                    *pos += 1;
                    return Ok((nodes, Some(StopKind::End)));
                }
                if act == "else" {
                    if !inside_block {
                        return Err(TemplateError::Parse("unexpected {{else}}".into()));
                    }
                    *pos += 1;
                    return Ok((nodes, Some(StopKind::Else)));
                }
                if let Some(cond) = act.strip_prefix("else if").map(str::trim) {
                    if !inside_block {
                        return Err(TemplateError::Parse("unexpected {{else if}}".into()));
                    }
                    *pos += 1;
                    return Ok((nodes, Some(StopKind::ElseIf(cond.to_string()))));
                }

                *pos += 1;
                if let Some(cond_str) = strip_kw(act, "if") {
                    let mut branches = Vec::new();
                    let mut cur_cond = parse_pipeline(cond_str)?;
                    let mut else_branch = Vec::new();
                    loop {
                        let (body, stop) = parse_block(tokens, pos, true)?;
                        branches.push((cur_cond, body));
                        match stop {
                            Some(StopKind::End) => break,
                            Some(StopKind::Else) => {
                                let (eb, s2) = parse_block(tokens, pos, true)?;
                                if !matches!(s2, Some(StopKind::End)) {
                                    return Err(TemplateError::Parse(
                                        "expected {{end}} after {{else}}".into(),
                                    ));
                                }
                                else_branch = eb;
                                break;
                            }
                            Some(StopKind::ElseIf(next_cond)) => {
                                cur_cond = parse_pipeline(&next_cond)?;
                            }
                            None => return Err(TemplateError::Parse("unclosed {{if}}".into())),
                        }
                    }
                    nodes.push(Node::If {
                        branches,
                        else_branch,
                    });
                } else if let Some(range_str) = strip_kw(act, "range") {
                    let (key_var, val_var, pipeline) = parse_range_header(range_str)?;
                    let (body, stop) = parse_block(tokens, pos, true)?;
                    let else_branch = match stop {
                        Some(StopKind::End) => Vec::new(),
                        Some(StopKind::Else) => {
                            let (eb, s2) = parse_block(tokens, pos, true)?;
                            if !matches!(s2, Some(StopKind::End)) {
                                return Err(TemplateError::Parse("expected {{end}} after {{else}}".into()));
                            }
                            eb
                        }
                        _ => return Err(TemplateError::Parse("unclosed {{range}}".into())),
                    };
                    nodes.push(Node::Range {
                        key_var,
                        val_var,
                        pipeline,
                        body,
                        else_branch,
                    });
                } else if let Some(with_str) = strip_kw(act, "with") {
                    let pipeline = parse_pipeline(with_str)?;
                    let (body, stop) = parse_block(tokens, pos, true)?;
                    let else_branch = match stop {
                        Some(StopKind::End) => Vec::new(),
                        Some(StopKind::Else) => {
                            let (eb, s2) = parse_block(tokens, pos, true)?;
                            if !matches!(s2, Some(StopKind::End)) {
                                return Err(TemplateError::Parse("expected {{end}} after {{else}}".into()));
                            }
                            eb
                        }
                        _ => return Err(TemplateError::Parse("unclosed {{with}}".into())),
                    };
                    nodes.push(Node::With {
                        pipeline,
                        body,
                        else_branch,
                    });
                } else if let Some(def_str) = strip_kw(act, "define") {
                    let name = parse_quoted_name(def_str)?;
                    let (body, stop) = parse_block(tokens, pos, true)?;
                    if !matches!(stop, Some(StopKind::End)) {
                        return Err(TemplateError::Parse("unclosed {{define}}".into()));
                    }
                    nodes.push(Node::Define { name, body });
                } else if let Some(tmpl_str) = strip_kw(act, "template") {
                    let (name, rest) = split_quoted_name(tmpl_str)?;
                    let pipeline = if rest.is_empty() {
                        None
                    } else {
                        Some(parse_pipeline(rest)?)
                    };
                    nodes.push(Node::Template { name, pipeline });
                } else if let Some(block_str) = strip_kw(act, "block") {
                    let (name, rest) = split_quoted_name(block_str)?;
                    let pipeline = if rest.is_empty() {
                        parse_pipeline(".")?
                    } else {
                        parse_pipeline(rest)?
                    };
                    let (body, stop) = parse_block(tokens, pos, true)?;
                    if !matches!(stop, Some(StopKind::End)) {
                        return Err(TemplateError::Parse("unclosed {{block}}".into()));
                    }
                    nodes.push(Node::Block { name, pipeline, body });
                } else {
                    nodes.push(Node::Action(parse_pipeline(act)?));
                }
            }
        }
    }
    if inside_block {
        return Err(TemplateError::Parse("missing {{end}}".into()));
    }
    Ok((nodes, None))
}

fn strip_kw<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let rest = s.strip_prefix(kw)?;
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

fn parse_quoted_name(s: &str) -> Result<String, TemplateError> {
    let (name, rest) = split_quoted_name(s)?;
    if !rest.is_empty() {
        return Err(TemplateError::Parse(format!(
            "unexpected trailing tokens '{rest}'"
        )));
    }
    Ok(name)
}

fn split_quoted_name(s: &str) -> Result<(String, &str), TemplateError> {
    let s = s.trim();
    if let Some(after_open) = s.strip_prefix('"') {
        let bytes = after_open.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'"' && !(i > 0 && bytes[i - 1] == b'\\') {
                let raw = &s[..i + 2];
                let name: String = serde_json::from_str(raw)
                    .map_err(|e| TemplateError::Parse(format!("invalid template name {raw}: {e}")))?;
                return Ok((name, s[i + 2..].trim()));
            }
            i += 1;
        }
        return Err(TemplateError::Parse("unclosed string in template name".into()));
    }
    if let Some(after_open) = s.strip_prefix('`') {
        if let Some(end) = after_open.find('`') {
            return Ok((after_open[..end].to_string(), after_open[end + 1..].trim()));
        }
        return Err(TemplateError::Parse("unclosed backtick in template name".into()));
    }
    Err(TemplateError::Parse(format!(
        "expected quoted template name, got '{s}'"
    )))
}

fn parse_range_header(s: &str) -> Result<(Option<String>, Option<String>, Pipeline), TemplateError> {
    if let Some((lhs, rhs)) = split_assignment(s) {
        let vars: Vec<&str> = lhs.split(',').map(str::trim).collect();
        let pipeline = parse_pipeline(rhs)?;
        match vars.as_slice() {
            [v] => Ok((None, Some(clean_var(v)?), pipeline)),
            [k, v] => Ok((Some(clean_var(k)?), Some(clean_var(v)?), pipeline)),
            _ => Err(TemplateError::Parse(format!("invalid range assignment '{lhs}'"))),
        }
    } else {
        Ok((None, None, parse_pipeline(s)?))
    }
}

fn clean_var(v: &str) -> Result<String, TemplateError> {
    v.strip_prefix('$')
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| TemplateError::Parse(format!("expected $variable, got '{v}'")))
}

fn split_assignment(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut in_dq = false;
    let mut in_bt = false;
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_bt && b == b'"' && !(i > 0 && bytes[i - 1] == b'\\') {
            in_dq = !in_dq;
        } else if !in_dq && b == b'`' {
            in_bt = !in_bt;
        } else if !in_dq && !in_bt {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
            } else if depth == 0 && b == b':' && i + 1 < bytes.len() && bytes[i + 1] == b'=' {
                return Some((s[..i].trim(), s[i + 2..].trim()));
            } else if depth == 0
                && b == b'='
                && !(i > 0 && matches!(bytes[i - 1], b':' | b'=' | b'!' | b'<' | b'>'))
                && !(i + 1 < bytes.len() && bytes[i + 1] == b'=')
            {
                let lhs = s[..i].trim();
                if lhs.starts_with('$') {
                    return Some((lhs, s[i + 1..].trim()));
                }
            }
        }
        i += 1;
    }
    None
}

pub fn parse_pipeline(s: &str) -> Result<Pipeline, TemplateError> {
    let (assign_var, expr_str) = if let Some((lhs, rhs)) = split_assignment(s) {
        (Some(clean_var(lhs)?), rhs)
    } else {
        (None, s)
    };
    let parts = split_top_level(expr_str, b'|');
    let mut cmds = Vec::with_capacity(parts.len());
    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            return Err(TemplateError::Parse("empty pipeline command".into()));
        }
        cmds.push(parse_command(trimmed)?);
    }
    Ok(Pipeline { assign_var, cmds })
}

fn parse_command(s: &str) -> Result<Command, TemplateError> {
    let args = split_args(s)?;
    let mut items = Vec::with_capacity(args.len());
    for arg in args {
        items.push(parse_expr(&arg)?);
    }
    Ok(Command { items })
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_dq = false;
    let mut in_bt = false;
    for (i, &b) in bytes.iter().enumerate() {
        if !in_bt && b == b'"' && !(i > 0 && bytes[i - 1] == b'\\') {
            in_dq = !in_dq;
        } else if !in_dq && b == b'`' {
            in_bt = !in_bt;
        } else if !in_dq && !in_bt {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
        }
    }
    None
}

fn parse_expr(s: &str) -> Result<Expr, TemplateError> {
    if s.starts_with('(')
        && let Some(close_idx) = find_matching_paren(s)
    {
        let inner = &s[1..close_idx];
        let suffix = &s[close_idx + 1..];
        if suffix.is_empty() {
            return Ok(Expr::Paren(parse_pipeline(inner)?, Vec::new()));
        }
        if let Some(rest) = suffix.strip_prefix('.') {
            let segs: Vec<String> = rest.split('.').map(ToOwned::to_owned).collect();
            return Ok(Expr::Paren(parse_pipeline(inner)?, segs));
        }
    }
    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
        let unescaped: String = serde_json::from_str(s)
            .map_err(|e| TemplateError::Parse(format!("invalid string literal {s}: {e}")))?;
        return Ok(Expr::Literal(Value::String(unescaped)));
    }
    if s.starts_with('`') && s.ends_with('`') && s.len() >= 2 {
        return Ok(Expr::Literal(Value::String(s[1..s.len() - 1].to_string())));
    }
    if s == "true" {
        return Ok(Expr::Literal(Value::Bool(true)));
    }
    if s == "false" {
        return Ok(Expr::Literal(Value::Bool(false)));
    }
    if s == "nil" {
        return Ok(Expr::Literal(Value::Null));
    }
    if let Ok(n) = s.parse::<i64>() {
        return Ok(Expr::Literal(Value::Number(n.into())));
    }
    if let Ok(f) = s.parse::<f64>()
        && let Some(num) = serde_json::Number::from_f64(f)
    {
        return Ok(Expr::Literal(Value::Number(num)));
    }
    if s == "." {
        return Ok(Expr::DotPath(Vec::new()));
    }
    if let Some(rest) = s.strip_prefix('.') {
        let segs = rest.split('.').map(ToOwned::to_owned).collect();
        return Ok(Expr::DotPath(segs));
    }
    if let Some(rest) = s.strip_prefix('$') {
        let mut parts = rest.split('.');
        let var = parts.next().unwrap_or_default().to_string();
        let segs = parts.map(ToOwned::to_owned).collect();
        return Ok(Expr::VarPath(var, segs));
    }
    Ok(Expr::Ident(s.to_string()))
}

fn split_top_level(s: &str, delim: u8) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut in_dq = false;
    let mut in_bt = false;
    let mut depth = 0usize;
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_bt && b == b'"' && !(i > 0 && bytes[i - 1] == b'\\') {
            in_dq = !in_dq;
        } else if !in_dq && b == b'`' {
            in_bt = !in_bt;
        } else if !in_dq && !in_bt {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth = depth.saturating_sub(1);
            } else if depth == 0 && b == delim {
                out.push(&s[start..i]);
                start = i + 1;
            }
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

fn split_args(s: &str) -> Result<Vec<String>, TemplateError> {
    let mut out = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        if chars[i] == '"' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
        } else if chars[i] == '`' {
            i += 1;
            while i < chars.len() && chars[i] != '`' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
        } else if chars[i] == '(' {
            let mut depth = 0usize;
            let mut in_dq = false;
            while i < chars.len() {
                if chars[i] == '"' && !(i > 0 && chars[i - 1] == '\\') {
                    in_dq = !in_dq;
                } else if !in_dq {
                    if chars[i] == '(' {
                        depth += 1;
                    } else if chars[i] == ')' {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                }
                i += 1;
            }
            if depth != 0 {
                return Err(TemplateError::Parse("unclosed '(' in template command".into()));
            }
            // Support Go text/template chained field access on parenthesized pipelines, e.g. `(index .Items 0).Title`.
            if i < chars.len() && chars[i] == '.' {
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
            }
        } else {
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
        }
        out.push(chars[start..i].iter().collect());
    }
    Ok(out)
}
