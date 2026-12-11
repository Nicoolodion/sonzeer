//! HTTP range streaming shared by library audio and previews.

use std::time::SystemTime;

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::error::AppError;
use crate::storage::Storage;

/// Read audio from disk in 64 KiB blocks. The previous default (4 KiB) means
/// eight times as many wakeups and HTTP body frames for the same range.
const STREAM_BUFFER: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub fn len(&self) -> u64 {
        self.end - self.start + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeDecision {
    Full,
    Single(ByteRange),
    Unsatisfiable,
}

/// Parse a single `bytes=` range. Multi-range requests are rejected rather
/// than silently mis-served; clients that need them can issue two requests.
pub fn parse_range(raw: &str, size: u64) -> RangeDecision {
    let Some(spec) = raw.trim().strip_prefix("bytes=") else {
        return RangeDecision::Unsatisfiable;
    };
    if spec.contains(',') {
        return RangeDecision::Unsatisfiable;
    }
    let Some((start_s, end_s)) = spec.split_once('-') else {
        return RangeDecision::Unsatisfiable;
    };
    if size == 0 {
        return RangeDecision::Unsatisfiable;
    }

    if start_s.is_empty() {
        // Suffix range: last N bytes.
        let Ok(n) = end_s.trim().parse::<u64>() else {
            return RangeDecision::Unsatisfiable;
        };
        if n == 0 {
            return RangeDecision::Unsatisfiable;
        }
        let n = n.min(size);
        return RangeDecision::Single(ByteRange {
            start: size - n,
            end: size - 1,
        });
    }

    let Ok(start) = start_s.trim().parse::<u64>() else {
        return RangeDecision::Unsatisfiable;
    };
    if start >= size {
        return RangeDecision::Unsatisfiable;
    }
    let end = if end_s.trim().is_empty() {
        size - 1
    } else {
        match end_s.trim().parse::<u64>() {
            Ok(v) => v.min(size - 1),
            Err(_) => return RangeDecision::Unsatisfiable,
        }
    };
    if end < start {
        return RangeDecision::Unsatisfiable;
    }
    RangeDecision::Single(ByteRange { start, end })
}

pub struct StreamMeta {
    pub content_type: String,
    pub etag: String,
    pub last_modified: Option<SystemTime>,
    pub size: u64,
    pub disposition: Option<String>,
}

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(',')
                .any(|candidate| candidate.trim() == etag || candidate.trim() == "*")
        })
        .unwrap_or(false)
}

fn if_range_ok(headers: &HeaderMap, etag: &str, modified: Option<SystemTime>) -> bool {
    let Some(v) = headers
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    else {
        return true;
    };
    if v.starts_with('"') || v.starts_with("W/") {
        return v == etag;
    }
    if let Some(modified) = modified {
        if let Ok(parsed) = httpdate_parse(v) {
            return modified <= parsed;
        }
    }
    true
}

/// Parse the HTTP-date forms browsers actually send.
fn httpdate_parse(v: &str) -> Result<SystemTime, ()> {
    use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
    if let Ok(d) = DateTime::parse_from_rfc2822(v) {
        return Ok(d.with_timezone(&Utc).into());
    }
    for format in ["%a, %d %b %Y %H:%M:%S GMT", "%A, %d-%b-%y %H:%M:%S GMT"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(v, format) {
            return Ok(Utc.from_utc_datetime(&naive).into());
        }
    }
    Err(())
}

fn http_date(value: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Utc> = value.into();
    dt.format("%a, %d %b %Y %H:%M:%S GMT").to_string()
}

fn not_modified_since(headers: &HeaderMap, modified: Option<SystemTime>) -> bool {
    let (Some(value), Some(modified)) = (
        headers
            .get(header::IF_MODIFIED_SINCE)
            .and_then(|v| v.to_str().ok()),
        modified,
    ) else {
        return false;
    };
    httpdate_parse(value)
        .map(|since| modified <= since)
        .unwrap_or(false)
}

pub async fn serve(
    storage: &dyn Storage,
    headers: &HeaderMap,
    key: &str,
    meta: StreamMeta,
    head: bool,
) -> Result<Response, AppError> {
    let path = storage.absolute(key);
    if tokio::fs::metadata(&path).await.is_err() {
        return Err(AppError::not_found(
            "audio_not_ready",
            "Audio file is missing",
        ));
    }

    let mut builder = Response::builder()
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, &meta.etag)
        .header(header::CONTENT_TYPE, &meta.content_type)
        .header(header::CACHE_CONTROL, "private, max-age=0, must-revalidate");
    if let Some(disposition) = &meta.disposition {
        builder = builder.header(header::CONTENT_DISPOSITION, disposition);
    }
    if let Some(modified) = meta.last_modified {
        builder = builder.header(header::LAST_MODIFIED, http_date(modified));
    }

    if etag_matches(headers, &meta.etag) || not_modified_since(headers, meta.last_modified) {
        return Ok(builder
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
            .unwrap());
    }

    let requested = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .filter(|_| if_range_ok(headers, &meta.etag, meta.last_modified));

    let decision = requested
        .map(|raw| parse_range(raw, meta.size))
        .unwrap_or(RangeDecision::Full);

    match decision {
        RangeDecision::Unsatisfiable => Ok(builder
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{}", meta.size))
            .body(Body::empty())
            .unwrap()),
        RangeDecision::Full => {
            builder = builder
                .status(StatusCode::OK)
                .header(header::CONTENT_LENGTH, meta.size.to_string());
            if head {
                return Ok(builder.body(Body::empty()).unwrap());
            }
            let file = File::open(&path)
                .await
                .map_err(|e| AppError::internal(format!("open audio: {e}")))?;
            let stream = ReaderStream::with_capacity(file, STREAM_BUFFER);
            Ok(builder.body(Body::from_stream(stream)).unwrap())
        }
        RangeDecision::Single(range) => {
            let file = File::open(&path)
                .await
                .map_err(|e| AppError::internal(format!("open audio: {e}")))?;
            let mut file = file;
            file.seek(std::io::SeekFrom::Start(range.start))
                .await
                .map_err(|e| AppError::internal(format!("seek audio: {e}")))?;
            let limited = file.take(range.len());
            builder = builder
                .status(StatusCode::PARTIAL_CONTENT)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{}/{}", range.start, range.end, meta.size),
                )
                .header(header::CONTENT_LENGTH, range.len().to_string());
            if head {
                return Ok(builder.body(Body::empty()).unwrap());
            }
            let stream = ReaderStream::with_capacity(limited, STREAM_BUFFER);
            Ok(builder.body(Body::from_stream(stream)).unwrap())
        }
    }
}

/// Build a response with an in-memory body (covers, images).
pub fn bytes_response(content_type: &str, etag: &str, bytes: Vec<u8>) -> Response {
    let len = bytes.len();
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    if let Ok(v) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, v);
    }
    headers.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&len.to_string()).unwrap(),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_and_basic_ranges() {
        assert_eq!(
            parse_range("bytes=0-99", 1000),
            RangeDecision::Single(ByteRange { start: 0, end: 99 })
        );
        assert_eq!(
            parse_range("bytes=500-", 1000),
            RangeDecision::Single(ByteRange {
                start: 500,
                end: 999
            })
        );
        assert_eq!(
            parse_range("bytes=-100", 1000),
            RangeDecision::Single(ByteRange {
                start: 900,
                end: 999
            })
        );
        assert_eq!(
            parse_range("bytes=0-5000", 1000),
            RangeDecision::Single(ByteRange { start: 0, end: 999 })
        );
    }

    #[test]
    fn invalid_ranges_are_unsatisfiable() {
        assert_eq!(
            parse_range("bytes=1000-", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_range("bytes=10-9", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(
            parse_range("bytes=0-1,5-9", 1000),
            RangeDecision::Unsatisfiable
        );
        assert_eq!(parse_range("items=0-1", 1000), RangeDecision::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 1000), RangeDecision::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-", 0), RangeDecision::Unsatisfiable);
    }

    #[test]
    fn suffix_larger_than_file_clamps() {
        assert_eq!(
            parse_range("bytes=-5000", 100),
            RangeDecision::Single(ByteRange { start: 0, end: 99 })
        );
    }
}
