//! Typed application errors rendered as RFC 9457 problem details.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::json;

tokio::task_local! {
    /// Request id installed by the `request_id` middleware.
    pub static REQUEST_ID: String;
}

fn current_request_id() -> Option<String> {
    REQUEST_ID.try_with(|v| v.clone()).ok()
}

#[derive(Debug, Clone, Serialize)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub type_uri: String,
    pub title: String,
    pub status: u16,
    pub detail: String,
    pub instance: Option<String>,
    pub code: String,
    pub request_id: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{message}")]
    Api {
        status: StatusCode,
        code: &'static str,
        title: &'static str,
        message: String,
    },
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
    #[error("rate limited")]
    RateLimited { retry_after_secs: u64 },
}

impl AppError {
    pub fn new(
        status: StatusCode,
        code: &'static str,
        title: &'static str,
        message: impl Into<String>,
    ) -> Self {
        Self::Api {
            status,
            code,
            title,
            message: message.into(),
        }
    }

    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, "Invalid request", message)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::bad_request("validation_error", message)
    }

    pub fn unauthorized(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            code,
            "Authentication required",
            message,
        )
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code, "Forbidden", message)
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code, "Not found", message)
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, "Conflict", message)
    }

    pub fn quota(message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "quota_exceeded",
            "Quota exceeded",
            message,
        )
    }

    pub fn upstream(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(
            StatusCode::BAD_GATEWAY,
            code,
            "Upstream unavailable",
            message,
        )
    }

    pub fn not_entitled() -> Self {
        Self::forbidden(
            "not_entitled",
            "Track is not in your library. Save it or add it to a playlist first.",
        )
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Internal(anyhow::anyhow!(message.into()))
    }

    pub fn status(&self) -> StatusCode {
        match self {
            AppError::Api { status, .. } => *status,
            AppError::Database(sqlx::Error::RowNotFound) => StatusCode::NOT_FOUND,
            AppError::Database(_) | AppError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
            AppError::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
        }
    }

    fn parts(&self) -> (&'static str, &'static str, String) {
        match self {
            AppError::Api {
                code,
                title,
                message,
                ..
            } => (code, title, message.clone()),
            AppError::Database(sqlx::Error::RowNotFound) => (
                "not_found",
                "Not found",
                "The requested resource does not exist".into(),
            ),
            AppError::Database(sqlx::Error::Database(db)) if db.is_unique_violation() => (
                "conflict",
                "Conflict",
                "A resource with those unique fields already exists".into(),
            ),
            AppError::Database(_) => (
                "internal_error",
                "Internal error",
                "The database operation failed".into(),
            ),
            AppError::Internal(_) => (
                "internal_error",
                "Internal error",
                "An unexpected error occurred".into(),
            ),
            AppError::RateLimited { .. } => (
                "rate_limited",
                "Too many requests",
                "Slow down and try again later".into(),
            ),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let status = self.status();
        let (code, title, detail) = self.parts();

        if status.is_server_error() {
            tracing::error!(error = %self, code, "request failed");
        }

        let body = ProblemDetails {
            type_uri: format!("https://sonzeer.local/problems/{code}"),
            title: title.to_string(),
            status: status.as_u16(),
            detail,
            instance: None,
            code: code.to_string(),
            request_id: current_request_id(),
        };

        let mut response = (status, axum::Json(body)).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if let AppError::RateLimited { retry_after_secs } = self {
            if let Ok(v) = HeaderValue::from_str(&retry_after_secs.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, v);
            }
        }
        response
    }
}

pub type ApiResult<T> = Result<T, AppError>;

/// Small helper for constructing the common "malformed JSON" error.
pub fn json_body_error(err: impl std::fmt::Display) -> AppError {
    AppError::validation(format!("invalid JSON body: {err}"))
}

/// A problem-details body usable outside the error type (e.g. in tests).
pub fn problem_body(code: &str, status: StatusCode, detail: &str) -> serde_json::Value {
    json!({
        "type": format!("https://sonzeer.local/problems/{code}"),
        "title": code,
        "status": status.as_u16(),
        "detail": detail,
        "code": code,
    })
}
