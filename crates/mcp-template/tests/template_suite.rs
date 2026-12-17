use std::collections::BTreeMap;

use mcp_template::{TemplateContext, render_template};
use serde_json::json;

#[test]
fn renders_unla_config_and_tool_templates() {
    let mut ctx =
        TemplateContext::new().with_env_map(BTreeMap::from([("AUTH_TOKEN".into(), "secret-123".into())]));
    ctx.args.insert("username".into(), json!("alice"));
    ctx.args.insert("email".into(), json!("alice@example.com"));
    ctx.config.insert("Cookie".into(), "123".into());
    ctx.request
        .headers
        .insert("Authorization".into(), "Bearer req-tok".into());
    ctx.response.data = json!({ "id": "u-1", "username": "alice" });

    assert_eq!(
        render_template(r#"Bearer {{ env "AUTH_TOKEN" }}"#, &ctx).unwrap(),
        "Bearer secret-123"
    );
    assert_eq!(
        render_template("http://localhost:5236/users/email/{{.Args.email}}", &ctx).unwrap(),
        "http://localhost:5236/users/email/alice@example.com"
    );
    assert_eq!(
        render_template("{{.Request.Headers.Authorization}}", &ctx).unwrap(),
        "Bearer req-tok"
    );
    assert_eq!(
        render_template(
            r#"{"id":"{{.Response.Data.id}}","user":"{{.Response.Data.username}}"}"#,
            &ctx
        )
        .unwrap(),
        r#"{"id":"u-1","user":"alice"}"#
    );
}

#[test]
fn supports_pipelines_sprig_control_flow_and_unla_funcs() {
    let mut ctx = TemplateContext::new();
    ctx.args.insert("name".into(), json!("  bob  "));
    ctx.args.insert("items".into(), json!(["a", "b", "c"]));
    ctx.args
        .insert("payload".into(), json!(r#"[{"k":"v1"},{"k":"v2"}]"#));

    // Sprig pipeline + default
    assert_eq!(
        render_template(r#"{{ .Args.name | trim | upper }}"#, &ctx).unwrap(),
        "BOB"
    );
    assert_eq!(
        render_template(r#"{{ .Args.missing | default "fallback" }}"#, &ctx).unwrap(),
        "fallback"
    );

    // Control flow: if / else / range / trim whitespace
    let tmpl = r#"{{- if .Args.missing }}no{{- else }}yes:{{- range $i, $v := .Args.items }}[{{$i}}={{$v}}]{{- end }}{{- end }}"#;
    assert_eq!(render_template(tmpl, &ctx).unwrap(), "yes:[0=a][1=b][2=c]");

    // fromJSON + safeGetOr + toJSON
    let json_tmpl = r#"{{ $arr := fromJSON .Args.payload }}{{ safeGetOr "1.k" $arr "none" }}"#;
    assert_eq!(render_template(json_tmpl, &ctx).unwrap(), "v2");
}

#[test]
fn supports_root_dollar_var_reassignment_negative_literals_and_extended_sprig() {
    let mut ctx = TemplateContext::new();
    ctx.args.insert("prefix".into(), json!("item"));
    ctx.args.insert("list".into(), json!(["x", "y"]));
    ctx.request.insert_header("x-api-key", "k-999".into());

    // Root `$` accessible inside `range` and `with`
    assert_eq!(
        render_template(
            r#"{{- range .Args.list }}[{{$.Args.prefix}}:{{.}}]{{- end }}"#,
            &ctx
        )
        .unwrap(),
        "[item:x][item:y]"
    );

    // Negative literal not broken by trim marker `{{-`
    assert_eq!(render_template("{{-1}}", &ctx).unwrap(), "-1");

    // Reassignment `$x = ...`
    assert_eq!(
        render_template(r#"{{$x := 1}}{{$x = add $x 2}}{{$x}}"#, &ctx).unwrap(),
        "3"
    );

    // Canonicalized header lookup + case-insensitive fallback
    assert_eq!(
        render_template("{{.Request.Headers.X-Api-Key}}", &ctx).unwrap(),
        "k-999"
    );

    // printf, list/dict/keys/quote/substr/toJson/fromJson
    assert_eq!(
        render_template(r#"{{printf "%s=%d (%.1f)" "n" 7 3.14}}"#, &ctx).unwrap(),
        "n=7 (3.1)"
    );
    assert_eq!(
        render_template(r#"{{ $d := dict "a" 1 "b" 2 }}{{ get $d "b" }}"#, &ctx).unwrap(),
        "2"
    );
    assert_eq!(
        render_template(r#"{{ list "a" "b" "a" | uniq | join "," }}"#, &ctx).unwrap(),
        "a,b"
    );
}

#[test]
fn supports_define_template_block_regex_and_kind_checks() {
    let mut ctx = TemplateContext::new();
    ctx.args.insert("email".into(), json!("alice+dev@example.com"));
    ctx.args.insert("tags".into(), json!(["v1", "v2"]));

    // {{define}} + {{template}} + {{block}}
    let sub_tmpl = r#"{{- define "badge" }}[{{.}}]{{- end }}{{- range .Args.tags }}{{ template "badge" . }}{{- end }}{{- block "tail" .Args.email }}:{{.}}{{- end }}"#;
    assert_eq!(
        render_template(sub_tmpl, &ctx).unwrap(),
        "[v1][v2]:alice+dev@example.com"
    );

    // regexMatch / regexFind / regexReplaceAll / regexSplit / kindIs
    assert_eq!(
        render_template(r#"{{ regexMatch "^[a-z+]+@example\\.com$" .Args.email }}"#, &ctx).unwrap(),
        "true"
    );
    assert_eq!(
        render_template(r#"{{ regexReplaceAll "\\+[^@]+" .Args.email "" }}"#, &ctx).unwrap(),
        "alice@example.com"
    );
    assert_eq!(
        render_template(r#"{{ regexSplit "[,;]+" "a,b;c" -1 | join "|" }}"#, &ctx).unwrap(),
        "a|b|c"
    );
    assert_eq!(
        render_template(r#"{{ kindIs "slice" .Args.tags }}"#, &ctx).unwrap(),
        "true"
    );
}

#[test]
fn supports_extended_sprig_crypto_path_base32_date_and_rand() {
    let mut ctx = TemplateContext::new();
    ctx.args.insert("obj".into(), json!({"a": 1}));

    // sha256sum("hello")
    assert_eq!(
        render_template(r#"{{ sha256sum "hello" }}"#, &ctx).unwrap(),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
    // mustToJson / toRawJson / mustToPrettyJson
    assert_eq!(
        render_template(r#"{{ mustToJson .Args.obj }}"#, &ctx).unwrap(),
        r#"{"a":1}"#
    );
    assert_eq!(
        render_template(r#"{{ toRawJson .Args.obj }}"#, &ctx).unwrap(),
        r#"{"a":1}"#
    );
    assert!(
        render_template(r#"{{ mustToPrettyJson .Args.obj }}"#, &ctx)
            .unwrap()
            .contains("\n")
    );
    // Path functions: base / dir / ext / clean / isAbs
    assert_eq!(
        render_template(r#"{{ base "/a/b/file.yaml" }}"#, &ctx).unwrap(),
        "file.yaml"
    );
    assert_eq!(
        render_template(r#"{{ dir "/a/b/file.yaml" }}"#, &ctx).unwrap(),
        "/a/b"
    );
    assert_eq!(
        render_template(r#"{{ ext "/a/b/file.yaml" }}"#, &ctx).unwrap(),
        ".yaml"
    );
    assert_eq!(
        render_template(r#"{{ clean "/a//b/../c/" }}"#, &ctx).unwrap(),
        "/a/c"
    );
    assert_eq!(render_template(r#"{{ isAbs "/a/b" }}"#, &ctx).unwrap(), "true");
    assert_eq!(render_template(r#"{{ isAbs "rel/b" }}"#, &ctx).unwrap(), "false");
    // htmlDate
    assert_eq!(
        render_template(r#"{{ htmlDate "2026-12-06T12:34:56Z" }}"#, &ctx).unwrap(),
        "2026-12-06"
    );
    // b32enc / b32dec round-trip
    assert_eq!(
        render_template(r#"{{ b32enc "hello" | b32dec }}"#, &ctx).unwrap(),
        "hello"
    );
    // randAlphaNum / randAlpha / randNumeric / randAscii
    let alnum = render_template(r#"{{ randAlphaNum 12 }}"#, &ctx).unwrap();
    assert_eq!(alnum.len(), 12);
    assert!(alnum.chars().all(|c| c.is_ascii_alphanumeric()));
    let digits = render_template(r#"{{ randNumeric 8 }}"#, &ctx).unwrap();
    assert_eq!(digits.len(), 8);
    assert!(digits.chars().all(|c| c.is_ascii_digit()));
}

#[test]
fn exposes_request_jwt_claims_and_merges_cleanly() {
    use mcp_template::context::RequestWrapper;

    let mut base = RequestWrapper::default();
    base.claims.insert("user_id".into(), json!("u-100"));
    base.claims
        .insert("org".into(), json!({ "id": "org-7", "tier": "pro" }));
    base.claims.insert("scopes".into(), json!(["read", "write"]));
    base.jwt_verified = true;

    let mut ctx = TemplateContext::new();
    ctx.request = base.clone();

    assert_eq!(
        render_template(r#"{{ .Request.Claims.user_id }}"#, &ctx).unwrap(),
        "u-100"
    );
    assert_eq!(
        render_template(r#"{{ .Request.Claims.org.id }}"#, &ctx).unwrap(),
        "org-7"
    );
    assert_eq!(
        render_template(r#"{{ .Request.Claims.scopes | join "," }}"#, &ctx).unwrap(),
        "read,write"
    );
    assert_eq!(
        render_template(r#"{{ safeGetOr .Request.Claims "missing" "fallback" }}"#, &ctx).unwrap(),
        "fallback"
    );
    assert_eq!(
        render_template(r#"{{ .Request.Claims.missing }}"#, &ctx).unwrap(),
        ""
    );

    // Unverified live request preserves session claims (Legacy SSE `/message` carry-over)
    let live_no_jwt = RequestWrapper::default();
    let merged_keep = base.merge(&live_no_jwt);
    assert!(merged_keep.jwt_verified);
    assert_eq!(merged_keep.claims.get("user_id"), Some(&json!("u-100")));

    // Freshly verified live request replaces claims completely (prevents stale claim leak)
    let mut live_new_jwt = RequestWrapper::default();
    live_new_jwt.claims.insert("user_id".into(), json!("u-200"));
    live_new_jwt.jwt_verified = true;
    let merged_replace = base.merge(&live_new_jwt);
    assert!(merged_replace.jwt_verified);
    assert_eq!(merged_replace.claims.get("user_id"), Some(&json!("u-200")));
    assert!(!merged_replace.claims.contains_key("org"));
}
