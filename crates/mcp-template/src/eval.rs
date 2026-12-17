use std::collections::BTreeMap;

use serde_json::Value;

use crate::context::TemplateContext;
use crate::error::TemplateError;
use crate::funcs::{call_function, is_truthy, lookup_path, value_to_string};
use crate::parser::{Command, Expr, Node, Pipeline, parse};

pub fn render_template(tmpl: &str, ctx: &TemplateContext) -> Result<String, TemplateError> {
    let nodes = parse(tmpl)?;
    let mut defs = BTreeMap::new();
    collect_defines(&nodes, &mut defs);

    let root = ctx.to_root_value();
    let mut vars = BTreeMap::new();
    // Root context variable `$` matching Go text/template semantics.
    vars.insert(String::new(), root.clone());
    let mut out = String::new();
    eval_nodes(&nodes, &root, &mut vars, &defs, ctx, &mut out, 0)?;
    Ok(out)
}

fn collect_defines(nodes: &[Node], defs: &mut BTreeMap<String, Vec<Node>>) {
    for node in nodes {
        match node {
            Node::Define { name, body } => {
                defs.insert(name.clone(), body.clone());
                collect_defines(body, defs);
            }
            Node::Block { name, body, .. } => {
                defs.entry(name.clone()).or_insert_with(|| body.clone());
                collect_defines(body, defs);
            }
            Node::If {
                branches,
                else_branch,
            } => {
                for (_, b) in branches {
                    collect_defines(b, defs);
                }
                collect_defines(else_branch, defs);
            }
            Node::Range {
                body, else_branch, ..
            }
            | Node::With {
                body, else_branch, ..
            } => {
                collect_defines(body, defs);
                collect_defines(else_branch, defs);
            }
            Node::Text(_) | Node::Action(_) | Node::Template { .. } => {}
        }
    }
}

fn eval_nodes(
    nodes: &[Node],
    dot: &Value,
    vars: &mut BTreeMap<String, Value>,
    defs: &BTreeMap<String, Vec<Node>>,
    ctx: &TemplateContext,
    out: &mut String,
    depth: usize,
) -> Result<(), TemplateError> {
    if depth > 64 {
        return Err(TemplateError::Eval("exceeded max template nesting depth".into()));
    }
    for node in nodes {
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Define { .. } => {}
            Node::Template { name, pipeline } => {
                let body = defs
                    .get(name)
                    .ok_or_else(|| TemplateError::Eval(format!("template '{name}' not defined")))?;
                let sub_dot = match pipeline {
                    Some(p) => eval_pipeline(p, dot, vars, ctx)?,
                    None => Value::Null,
                };
                let mut sub_vars = BTreeMap::new();
                sub_vars.insert(String::new(), sub_dot.clone());
                eval_nodes(body, &sub_dot, &mut sub_vars, defs, ctx, out, depth + 1)?;
            }
            Node::Block { name, pipeline, body } => {
                let sub_dot = eval_pipeline(pipeline, dot, vars, ctx)?;
                let target = defs.get(name).unwrap_or(body);
                let mut sub_vars = BTreeMap::new();
                sub_vars.insert(String::new(), sub_dot.clone());
                eval_nodes(target, &sub_dot, &mut sub_vars, defs, ctx, out, depth + 1)?;
            }
            Node::Action(pipeline) => {
                let assigned = pipeline.assign_var.is_some();
                let val = eval_pipeline(pipeline, dot, vars, ctx)?;
                if !assigned {
                    out.push_str(&value_to_string(&val));
                }
            }
            Node::If {
                branches,
                else_branch,
            } => {
                let mut matched = false;
                for (cond, body) in branches {
                    let val = eval_pipeline(cond, dot, vars, ctx)?;
                    if is_truthy(&val) {
                        eval_nodes(body, dot, vars, defs, ctx, out, depth + 1)?;
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    eval_nodes(else_branch, dot, vars, defs, ctx, out, depth + 1)?;
                }
            }
            Node::With {
                pipeline,
                body,
                else_branch,
            } => {
                let val = eval_pipeline(pipeline, dot, vars, ctx)?;
                if is_truthy(&val) {
                    eval_nodes(body, &val, vars, defs, ctx, out, depth + 1)?;
                } else {
                    eval_nodes(else_branch, dot, vars, defs, ctx, out, depth + 1)?;
                }
            }
            Node::Range {
                key_var,
                val_var,
                pipeline,
                body,
                else_branch,
            } => {
                let val = eval_pipeline(pipeline, dot, vars, ctx)?;
                match val {
                    Value::Array(arr) if !arr.is_empty() => {
                        for (idx, item) in arr.iter().enumerate() {
                            if let Some(kv) = key_var {
                                vars.insert(kv.clone(), Value::Number((idx as u64).into()));
                            }
                            if let Some(vv) = val_var {
                                vars.insert(vv.clone(), item.clone());
                            }
                            eval_nodes(body, item, vars, defs, ctx, out, depth + 1)?;
                        }
                    }
                    Value::Object(map) if !map.is_empty() => {
                        for (k, v) in &map {
                            if let Some(kv) = key_var {
                                vars.insert(kv.clone(), Value::String(k.clone()));
                            }
                            if let Some(vv) = val_var {
                                vars.insert(vv.clone(), v.clone());
                            }
                            eval_nodes(body, v, vars, defs, ctx, out, depth + 1)?;
                        }
                    }
                    _ => {
                        eval_nodes(else_branch, dot, vars, defs, ctx, out, depth + 1)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn eval_pipeline(
    pipeline: &Pipeline,
    dot: &Value,
    vars: &mut BTreeMap<String, Value>,
    ctx: &TemplateContext,
) -> Result<Value, TemplateError> {
    let mut piped: Option<Value> = None;
    for cmd in &pipeline.cmds {
        piped = Some(eval_command(cmd, piped, dot, vars, ctx)?);
    }
    let result = piped.unwrap_or(Value::Null);
    if let Some(var) = &pipeline.assign_var {
        vars.insert(var.clone(), result.clone());
    }
    Ok(result)
}

fn eval_command(
    cmd: &Command,
    piped: Option<Value>,
    dot: &Value,
    vars: &mut BTreeMap<String, Value>,
    ctx: &TemplateContext,
) -> Result<Value, TemplateError> {
    let first = cmd
        .items
        .first()
        .ok_or_else(|| TemplateError::Eval("empty command".into()))?;

    if let Expr::Ident(fn_name) = first {
        let mut args = Vec::with_capacity(cmd.items.len());
        for expr in &cmd.items[1..] {
            args.push(eval_expr(expr, dot, vars, ctx)?);
        }
        if let Some(p) = piped {
            args.push(p);
        }
        return call_function(fn_name, &args, ctx);
    }

    if cmd.items.len() == 1 && piped.is_none() {
        return eval_expr(first, dot, vars, ctx);
    }

    Err(TemplateError::Eval(
        "non-function command cannot take arguments".into(),
    ))
}

fn eval_expr(
    expr: &Expr,
    dot: &Value,
    vars: &mut BTreeMap<String, Value>,
    ctx: &TemplateContext,
) -> Result<Value, TemplateError> {
    match expr {
        Expr::Literal(v) => Ok(v.clone()),
        Expr::DotPath(segs) => Ok(lookup_path(dot, segs)),
        Expr::VarPath(name, segs) => {
            let base = vars.get(name).unwrap_or(&Value::Null);
            Ok(lookup_path(base, segs))
        }
        Expr::Ident(fn_name) => call_function(fn_name, &[], ctx),
        Expr::Paren(pipeline, segs) => {
            let val = eval_pipeline(pipeline, dot, vars, ctx)?;
            if segs.is_empty() {
                Ok(val)
            } else {
                Ok(lookup_path(&val, segs))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn paren_chained_field_access() {
        let mut ctx = TemplateContext::new();
        ctx.response.data = json!({
            "items": [{"title": "alpha-123", "nested": {"k": "ok"}}]
        });
        let out = render_template(
            r#"{{ regexReplaceAll "[0-9]+" (index .Response.Data.items 0).title "" }}:{{ (index .Response.Data.items 0).nested.k }}"#,
            &ctx,
        )
        .unwrap();
        assert_eq!(out, "alpha-:ok");
    }
}
