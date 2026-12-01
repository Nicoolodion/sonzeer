//! Logging setup. JSON in production, human-readable locally.

use tracing_subscriber::filter::{EnvFilter, LevelFilter};
use tracing_subscriber::prelude::*;

pub fn init(format: &str, default_level: &str) {
    let filter = EnvFilter::try_from_env("SONZZER_LOG")
        .or_else(|_| EnvFilter::try_new(default_level))
        .unwrap_or_else(|_| EnvFilter::new("info"));

    if format.eq_ignore_ascii_case("json") {
        let subscriber = tracing_subscriber::registry().with(filter).with(
            tracing_subscriber::fmt::layer()
                .json()
                .flatten_event(true)
                .with_current_span(true),
        );
        let _ = tracing::subscriber::set_global_default(subscriber);
    } else {
        let subscriber = tracing_subscriber::registry()
            .with(filter.add_directive(LevelFilter::INFO.into()))
            .with(tracing_subscriber::fmt::layer().compact());
        let _ = tracing::subscriber::set_global_default(subscriber);
    }
}
