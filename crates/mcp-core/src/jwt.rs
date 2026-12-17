use std::collections::BTreeMap;

use aws_lc_rs::hmac;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
}

/// Verify a tenant-scoped data-plane JWT using HMAC (`HS256`, `HS384`, or `HS512`) and `secret`.
///
/// - Rejects `alg: "none"`, asymmetric algorithms, and unknown algorithms.
/// - Validates standard numeric `exp` (`now <= exp`) and `nbf` (`now >= nbf`) claims when present.
/// - Returns the full JSON object payload as `BTreeMap<String, Value>` for template access via `.Request.Claims.*`.
pub fn verify_tenant_jwt(token: &str, secret: &[u8]) -> Result<BTreeMap<String, Value>, String> {
    if secret.is_empty() {
        return Err("tenant JWT secret is not configured".into());
    }

    let mut parts = token.split('.');
    let h = parts.next().ok_or("missing jwt header")?;
    let p = parts.next().ok_or("missing jwt payload")?;
    let s = parts.next().ok_or("missing jwt signature")?;
    if parts.next().is_some() || h.is_empty() || p.is_empty() || s.is_empty() {
        return Err("invalid jwt format".into());
    }

    let header_bytes = URL_SAFE_NO_PAD
        .decode(h.as_bytes())
        .map_err(|e| format!("invalid jwt header encoding: {e}"))?;
    let header: JwtHeader =
        serde_json::from_slice(&header_bytes).map_err(|e| format!("invalid jwt header json: {e}"))?;

    let alg = match header.alg.as_str() {
        "HS256" => hmac::HMAC_SHA256,
        "HS384" => hmac::HMAC_SHA384,
        "HS512" => hmac::HMAC_SHA512,
        other => return Err(format!("unsupported jwt signing algorithm: {other}")),
    };

    let signing_input = format!("{h}.{p}");
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(s.as_bytes())
        .map_err(|e| format!("invalid jwt signature encoding: {e}"))?;
    let key = hmac::Key::new(alg, secret);
    hmac::verify(&key, signing_input.as_bytes(), &sig_bytes)
        .map_err(|_| "invalid jwt signature".to_string())?;

    let payload_bytes = URL_SAFE_NO_PAD
        .decode(p.as_bytes())
        .map_err(|e| format!("invalid jwt payload encoding: {e}"))?;
    let payload: Value =
        serde_json::from_slice(&payload_bytes).map_err(|e| format!("invalid jwt payload json: {e}"))?;
    let obj = payload
        .as_object()
        .ok_or_else(|| "jwt payload must be a JSON object".to_string())?;

    let now = Utc::now().timestamp();
    if let Some(exp_val) = obj.get("exp")
        && let Some(exp) = json_numeric_timestamp(exp_val)
        && now > exp
    {
        return Err("token has expired".into());
    }
    if let Some(nbf_val) = obj.get("nbf")
        && let Some(nbf) = json_numeric_timestamp(nbf_val)
        && now < nbf
    {
        return Err("token is not valid yet".into());
    }

    Ok(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn json_numeric_timestamp(v: &Value) -> Option<i64> {
    if let Some(i) = v.as_i64() {
        Some(i)
    } else if let Some(u) = v.as_u64() {
        i64::try_from(u).ok()
    } else {
        v.as_f64().map(|f| f.floor() as i64)
    }
}
