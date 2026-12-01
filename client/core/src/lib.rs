//! Platform-independent core for the Sonzeer client.
//!
//! Nothing in this crate touches Tauri, the webview or the OS: it owns the
//! behaviours that must be identical on desktop and Android and that are worth
//! testing in isolation (token refresh, SSE parsing, queue semantics, cover
//! caching, preferences). The Tauri layer is a thin adapter over it.

pub mod api;
pub mod audio;
pub mod auth;
pub mod covers;
pub mod error;
pub mod prefs;
pub mod profiles;
pub mod queue;
pub mod range;
pub mod sse;

pub use error::{ApiError, ProblemDetails};
