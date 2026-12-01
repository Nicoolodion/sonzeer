//! Command-level error helpers. Everything the UI receives is a serializable
//! `ApiError`; no token, header or response body ever appears in one.

use sonzeer_core::error::ApiError;

pub fn store_error(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(0, "store_error", "Local storage error", error.to_string())
}

pub fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        0,
        "internal_error",
        "Something went wrong",
        error.to_string(),
    )
}
