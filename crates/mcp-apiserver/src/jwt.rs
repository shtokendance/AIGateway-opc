use aws_lc_rs::hmac;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::Utc;
use serde::{Deserialize, Serialize};

/// JWT claims 1:1 aligned with `unla/internal/auth/jwt/jwt.go` (`Claims` + `jwt.RegisteredClaims`).
/// Accepts legacy `sub` as an alias for `username` for backward compatibility.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    #[serde(default)]
    pub user_id: u64,
    #[serde(alias = "sub")]
    pub username: String,
    pub role: String,
    pub iat: i64,
    #[serde(default)]
    pub nbf: i64,
    pub exp: i64,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
}

#[derive(Clone)]
pub struct JwtService {
    key: hmac::Key,
    ttl_secs: i64,
}

impl JwtService {
    /// Strict constructor matching `unla/internal/auth/jwt/jwt.go:NewService`
    /// (rejects empty secrets, secrets shorter than 32 bytes, or non-positive durations).
    pub fn try_new(secret: &[u8], ttl_secs: i64) -> Result<Self, String> {
        if secret.is_empty() {
            return Err("secret key cannot be empty".into());
        }
        if secret.len() < 32 {
            return Err("secret key must be at least 32 characters".into());
        }
        if ttl_secs <= 0 {
            return Err("duration must be positive".into());
        }
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret),
            ttl_secs,
        })
    }

    pub fn new(secret: &[u8], ttl_secs: i64) -> Self {
        if secret.len() < 32 {
            tracing::warn!(
                secret_len = secret.len(),
                "JWT secret key is shorter than 32 bytes; configure a >=32-byte APISERVER_JWT_SECRET_KEY in production"
            );
        }
        Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret),
            ttl_secs: if ttl_secs > 0 { ttl_secs } else { 86_400 },
        }
    }

    pub fn issue(&self, user_id: u64, username: &str, role: &str) -> Result<String, String> {
        let now = Utc::now().timestamp();
        let claims = JwtClaims {
            user_id,
            username: username.to_string(),
            role: role.to_string(),
            iat: now,
            nbf: now,
            exp: now + self.ttl_secs,
        };
        let header_b64 = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let claims_json = serde_json::to_vec(&claims).map_err(|e| e.to_string())?;
        let claims_b64 = URL_SAFE_NO_PAD.encode(claims_json);
        let signing_input = format!("{header_b64}.{claims_b64}");
        let sig = hmac::sign(&self.key, signing_input.as_bytes());
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(sig.as_ref())
        ))
    }

    pub fn verify(&self, token: &str) -> Result<JwtClaims, String> {
        let mut parts = token.split('.');
        let h = parts.next().ok_or("missing header")?;
        let p = parts.next().ok_or("missing payload")?;
        let s = parts.next().ok_or("missing sig")?;
        if parts.next().is_some() {
            return Err("invalid jwt format".into());
        }

        // Enforce HS256 algorithm matching `jwt.SigningMethodHMAC` in Unla (`jwt.go:74`).
        let header_bytes = URL_SAFE_NO_PAD.decode(h.as_bytes()).map_err(|e| e.to_string())?;
        let header: JwtHeader = serde_json::from_slice(&header_bytes).map_err(|e| e.to_string())?;
        if header.alg != "HS256" {
            return Err("invalid signing algorithm".into());
        }

        let signing_input = format!("{h}.{p}");
        let sig_bytes = URL_SAFE_NO_PAD.decode(s.as_bytes()).map_err(|e| e.to_string())?;
        hmac::verify(&self.key, signing_input.as_bytes(), &sig_bytes)
            .map_err(|_| "invalid jwt signature".to_string())?;

        let claims_bytes = URL_SAFE_NO_PAD.decode(p.as_bytes()).map_err(|e| e.to_string())?;
        let claims: JwtClaims = serde_json::from_slice(&claims_bytes).map_err(|e| e.to_string())?;
        let now = Utc::now().timestamp();
        if now > claims.exp {
            return Err("token has expired".into());
        }
        if claims.nbf > 0 && now < claims.nbf {
            return Err("token is not valid yet".into());
        }
        if claims.username.is_empty() {
            return Err("invalid token".into());
        }
        Ok(claims)
    }
}
