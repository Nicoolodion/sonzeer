//! The one generic JSON command the UI uses for server calls.
//!
//! Keeping a single entry point is what guarantees that no token, instance
//! password or Authorization header can reach the webview: it sends a method,
//! a path and JSON, and gets JSON back.

use serde_json::Value;
use sonzeer_core::api::ApiResponse;
use sonzeer_core::error::ApiError;
use tauri::State;

use crate::state::AppState;

#[tauri::command]
pub async fn api_request(
    state: State<'_, AppState>,
    method: String,
    path: String,
    query: Option<Value>,
    body: Option<Value>,
) -> Result<ApiResponse, ApiError> {
    validate_path(&path)?;
    let pairs = query_pairs(query)?;
    let session = state.require_session().await?;
    session
        .client
        .request(&method, &path, pairs.as_deref(), body.as_ref())
        .await
}

fn validate_path(path: &str) -> Result<(), ApiError> {
    if !path.starts_with("/api/v1/") {
        return Err(ApiError::validation(
            "path must start with /api/v1/ (use a domain command for anything else)",
        ));
    }
    if path.contains("://") || path.contains("..") {
        return Err(ApiError::validation("invalid path"));
    }
    Ok(())
}

fn query_pairs(query: Option<Value>) -> Result<Option<Vec<(String, String)>>, ApiError> {
    let Some(query) = query else {
        return Ok(None);
    };
    let Some(object) = query.as_object() else {
        return Err(ApiError::validation("query must be a JSON object"));
    };
    let mut pairs = Vec::new();
    for (key, value) in object {
        match value {
            Value::Null => {}
            Value::Array(values) => {
                for item in values {
                    if let Some(text) = scalar(item) {
                        pairs.push((key.clone(), text));
                    }
                }
            }
            other => {
                if let Some(text) = scalar(other) {
                    pairs.push((key.clone(), text));
                }
            }
        }
    }
    Ok(Some(pairs))
}

fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_absolute_urls() {
        assert!(validate_path("https://evil.example/api/v1/x").is_err());
        assert!(validate_path("/api/v1/../admin").is_err());
        assert!(validate_path("/api/v1/search").is_ok());
        assert!(validate_path("/health/live").is_err());
    }

    #[test]
    fn flattens_query_arrays_and_skips_nulls() {
        let pairs = query_pairs(Some(serde_json::json!({
            "q": "a b",
            "limit": 20,
            "flag": true,
            "skip": null,
            "type": ["tracks", "albums"]
        })))
        .unwrap()
        .unwrap();
        assert!(pairs.contains(&("q".to_string(), "a b".to_string())));
        assert!(pairs.contains(&("limit".to_string(), "20".to_string())));
        assert!(pairs.contains(&("type".to_string(), "tracks".to_string())));
        assert!(pairs.contains(&("type".to_string(), "albums".to_string())));
        assert!(!pairs.iter().any(|(k, _)| k == "skip"));
    }
}
