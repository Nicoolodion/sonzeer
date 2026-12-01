//! Server-generated storage keys.
//!
//! Keys are never derived from user input, so no traversal is possible. They
//! are relative to `SONZEER_DATA_DIR` and stored verbatim in `audio_files` and
//! `covers.storage_path`.

use uuid::Uuid;

fn prefix(id: &str) -> (String, String) {
    let clean: String = id.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let a = clean.get(0..2).unwrap_or("00").to_string();
    let b = clean.get(2..4).unwrap_or("00").to_string();
    (a, b)
}

pub fn audio_key(audio_id: Uuid) -> String {
    let id = audio_id.to_string();
    let (a, b) = prefix(&id);
    format!("music/{a}/{b}/{id}.flac")
}

pub fn preview_key(user_id: Uuid, preview_id: Uuid) -> String {
    format!("previews/{user_id}/{preview_id}.flac")
}

pub fn cover_key(content_hash: &str) -> String {
    let (a, b) = prefix(content_hash);
    let ext = "jpg";
    format!("covers/{a}/{b}/{content_hash}.{ext}")
}

pub fn staging_key(job_id: Uuid, name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("staging/{job_id}/{safe}")
}

pub fn slskd_downloads_relative() -> &'static str {
    "slskd/downloads"
}
