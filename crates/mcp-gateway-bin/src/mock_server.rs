use std::collections::HashMap;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockNotification {
    #[serde(rename = "type", default)]
    pub notif_type: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub frequency: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockPreferences {
    #[serde(default)]
    pub is_public: bool,
    #[serde(default = "default_true")]
    pub show_email: bool,
    #[serde(default = "default_light")]
    pub theme: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub settings: Map<String, Value>,
    #[serde(default)]
    pub notifications: Vec<MockNotification>,
}

fn default_true() -> bool {
    true
}

fn default_light() -> String {
    "light".into()
}

impl Default for MockPreferences {
    fn default() -> Self {
        Self {
            is_public: false,
            show_email: true,
            theme: "light".into(),
            tags: Vec::new(),
            settings: Map::new(),
            notifications: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MockUser {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub preferences: MockPreferences,
}

#[derive(Clone, Default)]
struct MockState {
    users: Arc<RwLock<HashMap<String, MockUser>>>,
}

/// Built-in mock HTTP backend server matching `unla/cmd/mock-server/backend/http-server.go`
/// for out-of-the-box testing with `unla/configs/proxy-mock-server.yaml`.
pub fn mock_server_router() -> Router {
    let state = MockState::default();
    Router::new()
        .route("/users", post(create_user))
        .route("/users/email/{email}", get(get_user_by_email))
        .route("/users/{email}/preferences", put(update_preferences))
        .route("/users/{email}/avatar", post(update_avatar))
        .with_state(state)
}

async fn create_user(State(st): State<MockState>, Json(mut user): Json<MockUser>) -> Response {
    user.id = Uuid::new_v4().to_string();
    user.created_at = Utc::now().to_rfc3339();
    user.preferences = MockPreferences::default();
    st.users.write().await.insert(user.email.clone(), user.clone());
    (StatusCode::CREATED, Json(user)).into_response()
}

async fn get_user_by_email(State(st): State<MockState>, Path(email): Path<String>) -> Response {
    match st.users.read().await.get(&email).cloned() {
        Some(u) => Json(u).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": "user not found" }))).into_response(),
    }
}

async fn update_preferences(
    State(st): State<MockState>,
    Path(email): Path<String>,
    Json(prefs): Json<MockPreferences>,
) -> Response {
    let mut guard = st.users.write().await;
    let Some(user) = guard.get_mut(&email) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "user not found" }))).into_response();
    };
    user.preferences = prefs;
    Json(user.clone()).into_response()
}

async fn update_avatar(
    State(st): State<MockState>,
    Path(email): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !st.users.read().await.contains_key(&email) {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "user not found" }))).into_response();
    }
    let ct = headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let avatar_url = extract_form_field(ct, &body, "url").unwrap_or_default();
    if avatar_url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "missing url in form" })),
        )
            .into_response();
    }
    Json(json!({
        "message": "avatar updated",
        "avatarUrl": avatar_url
    }))
    .into_response()
}

fn extract_form_field(content_type: &str, body: &[u8], field: &str) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    if content_type.contains("multipart/form-data") {
        let boundary = content_type
            .split(';')
            .find_map(|p| p.trim().strip_prefix("boundary="))
            .map(|b| b.trim_matches('"'))?;
        let delim = format!("--{boundary}");
        let needle = format!("name=\"{field}\"");
        for part in text.split(&delim) {
            if let Some((hdrs, content)) = part.split_once("\r\n\r\n").or_else(|| part.split_once("\n\n"))
                && hdrs.contains(&needle)
            {
                return Some(
                    content
                        .trim_end_matches("\r\n")
                        .trim_end_matches('\n')
                        .to_string(),
                );
            }
        }
        return None;
    }
    // application/x-www-form-urlencoded fallback
    for pair in text.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == field
        {
            return Some(v.to_string());
        }
    }
    None
}
