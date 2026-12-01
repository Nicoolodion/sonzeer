//! Typed API errors mirroring the server's RFC 9457 problem details.
//!
//! The client never surfaces raw response bodies: only the stable `code`, the
//! human `detail` and the request id are kept. Tokens and headers are never
//! part of an error value, so these are safe to log, serialize to the webview
//! or show in a diagnostics export.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Problem document as produced by `Server/src/error.rs`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProblemDetails {
    #[serde(rename = "type", default)]
    pub type_uri: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: u16,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub instance: Option<String>,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub request_id: Option<String>,
}

/// Flat, serializable error handed to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub title: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_secs: Option<u64>,
}

impl ApiError {
    pub fn new(status: u16, code: &str, title: &str, detail: impl Into<String>) -> Self {
        Self {
            status,
            code: code.to_string(),
            title: title.to_string(),
            detail: detail.into(),
            request_id: None,
            retry_after_secs: None,
        }
    }

    /// A transport failure (DNS, TLS, timeout). Status 0 means "no response".
    pub fn validation(detail: impl Into<String>) -> Self {
        Self::new(400, "validation_error", "Invalid request", detail)
    }

    pub fn network(detail: impl Into<String>) -> Self {
        Self::new(0, "network_error", "Network error", detail)
    }

    /// The profile has no usable session; the UI must show login.
    pub fn not_authenticated(detail: impl Into<String>) -> Self {
        Self::new(401, "not_authenticated", "Signed out", detail)
    }

    pub fn from_problem(problem: ProblemDetails) -> Self {
        let status = if problem.status == 0 {
            400
        } else {
            problem.status
        };
        Self {
            status,
            code: if problem.code.is_empty() {
                "error".to_string()
            } else {
                problem.code
            },
            title: if problem.title.is_empty() {
                "Request failed".to_string()
            } else {
                problem.title
            },
            detail: problem.detail,
            request_id: problem.request_id,
            retry_after_secs: None,
        }
    }

    /// Parse an error response. Falls back to a generic error when the body is
    /// not a problem document (a proxy HTML page, for instance).
    pub fn from_response(status: u16, body: &[u8], retry_after_secs: Option<u64>) -> Self {
        let parsed = serde_json::from_slice::<ProblemDetails>(body)
            .ok()
            .map(|mut p| {
                if p.status == 0 {
                    p.status = status;
                }
                p
            });
        let mut error = match parsed {
            Some(problem) => Self::from_problem(problem),
            None => {
                let fallback = match status {
                    401 => ("unauthorized", "Authentication required"),
                    403 => ("forbidden", "Forbidden"),
                    404 => ("not_found", "Not found"),
                    409 => ("conflict", "Conflict"),
                    429 => ("rate_limited", "Too many requests"),
                    500..=599 => ("server_error", "Server error"),
                    _ => ("error", "Request failed"),
                };
                Self::new(status, fallback.0, fallback.1, String::new())
            }
        };
        error.status = status;
        error.retry_after_secs = retry_after_secs;
        error
    }

    pub fn is_unauthorized(&self) -> bool {
        self.status == 401
    }

    pub fn is_rate_limited(&self) -> bool {
        self.status == 429
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{} ({})", self.title, self.code)
        } else {
            write!(f, "{}: {} ({})", self.title, self.detail, self.code)
        }
    }
}

impl std::error::Error for ApiError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_problem_details() {
        let body = br#"{
            "type":"about:blank","title":"Authentication required","status":401,
            "detail":"Refresh token is invalid","code":"invalid_credentials",
            "request_id":"abc"
        }"#;
        let error = ApiError::from_response(401, body, None);
        assert_eq!(error.code, "invalid_credentials");
        assert_eq!(error.status, 401);
        assert_eq!(error.request_id.as_deref(), Some("abc"));
        assert!(error.is_unauthorized());
    }

    #[test]
    fn falls_back_on_html() {
        let error = ApiError::from_response(502, b"<html>bad gateway</html>", Some(7));
        assert_eq!(error.code, "server_error");
        assert_eq!(error.status, 502);
        assert_eq!(error.retry_after_secs, Some(7));
        assert!(error.detail.is_empty());
    }

    #[test]
    fn detail_is_never_leaked_from_headers() {
        let error = ApiError::from_response(403, br#"{"code":"not_entitled"}"#, None);
        assert_eq!(error.detail, "");
        assert!(!error.to_string().to_lowercase().contains("bearer"));
    }
}
