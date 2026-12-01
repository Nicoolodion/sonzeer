//! Pure candidate scoring, ported verbatim from `app/providers/soulseek.py`.
//! No network, no database: this is the module the regression fixtures cover.

use serde::{Deserialize, Serialize};

use crate::acquisition::identity::{fold, Track};
use crate::fuzzy::{partial_ratio, token_set_ratio};

pub const LOSSLESS_EXT: &[&str] = &[
    ".flac", ".wav", ".ape", ".aiff", ".aif", ".alac", ".dsf", ".dff", ".wv", ".tta", ".shn",
];
pub const LOSSY_EXT: &[&str] = &[".mp3", ".m4a", ".aac", ".ogg", ".opus", ".wma", ".mpc"];
pub const NEEDS_CONVERSION: &[&str] = &[
    ".ape", ".wv", ".tta", ".shn", ".alac", ".aiff", ".aif", ".wav",
];

pub const DECOY_HINTS: &[&str] = &[
    "instrumental",
    "karaoke",
    "cover",
    "remix",
    "live at",
    "reaction",
    "sped up",
    "slowed",
    "8d",
    "tribute",
];

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchResponse {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub files: Vec<SearchFile>,
    #[serde(default = "default_true")]
    pub slots_free: bool,
    #[serde(default)]
    pub speed: i64,
    #[serde(default)]
    pub queue: i64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SearchFile {
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub extension: String,
    #[serde(default, rename = "isLocked")]
    pub is_locked: bool,
    #[serde(default, rename = "bitDepth")]
    pub bit_depth: Option<i32>,
    #[serde(default, rename = "sampleRate")]
    pub sample_rate: Option<i32>,
    #[serde(default)]
    pub length: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub username: String,
    pub filename: String,
    pub size: i64,
    pub ext: String,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub length: Option<f64>,
    pub slots_free: bool,
    pub upload_speed: i64,
    pub queue_length: i64,
    pub score: f64,
    pub reasons: Vec<String>,
}

impl Candidate {
    pub fn lossless(&self) -> bool {
        LOSSLESS_EXT.contains(&self.ext.as_str())
    }

    pub fn needs_conversion(&self) -> bool {
        NEEDS_CONVERSION.contains(&self.ext.as_str())
    }

    /// Quality tier: avoids racing a 16/44.1 peer against a 24/192 one.
    pub fn tier(&self) -> (i32, i32) {
        (
            self.bit_depth.unwrap_or(16),
            self.sample_rate.unwrap_or(44100),
        )
    }

    pub fn basename(&self) -> String {
        self.filename
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or(&self.filename)
            .to_string()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "username": self.username,
            "filename": self.filename,
            "size": self.size,
            "ext": self.ext,
            "bit_depth": self.bit_depth,
            "sample_rate": self.sample_rate,
            "length": self.length,
            "lossless": self.lossless(),
            "score": (self.score * 1000.0).round() / 1000.0,
            "reasons": self.reasons,
        })
    }
}

pub fn score_candidate(track: &Track, cand: &mut Candidate, name_n: &str, folder_n: &str) {
    let want_t = fold(&track.title);
    let want_a = fold(&track.artist);
    let want_al = fold(&track.album);
    let want_len = track.duration;
    let mut score = 0.0f64;

    // ---- title ----------------------------------------------------------
    let mut t_s = if want_t.is_empty() {
        0.0
    } else {
        token_set_ratio(&want_t, name_n) / 100.0
    };
    if !want_t.is_empty() && name_n.contains(&want_t) {
        let extra =
            name_n.split_whitespace().count() as i64 - want_t.split_whitespace().count() as i64;
        if extra >= 2 {
            t_s *= 0.6;
            cand.reasons.push("longer-title".into());
        } else if extra == 1 {
            t_s *= 0.88;
        }
    }
    if DECOY_HINTS.iter().any(|h| name_n.contains(h)) {
        t_s *= 0.5;
        cand.reasons.push("decoy-word".into());
    }
    score += 0.52 * t_s;

    // ---- artist ---------------------------------------------------------
    if want_a.is_empty() {
        // No artist in the canonical identity; nothing to score here.
    } else {
        let a_name = partial_ratio(&want_a, name_n);
        let a_fold = if folder_n.is_empty() {
            0.0
        } else {
            partial_ratio(&want_a, folder_n)
        };
        let a_s = a_name.max(a_fold) / 100.0;
        if a_s < 0.70 {
            score -= 0.38;
            cand.reasons.push("artist-miss".into());
        } else {
            score += 0.20 * a_s;
            if a_s > 0.92 {
                cand.reasons.push("artist-ok".into());
            }
        }
    }

    // ---- album ----------------------------------------------------------
    if !want_al.is_empty() && !folder_n.is_empty() {
        let al = partial_ratio(&want_al, folder_n) / 100.0;
        if al > 0.88 {
            score += 0.14;
            cand.reasons.push("album-hit".into());
        } else if al < 0.55 {
            cand.reasons.push("album-miss".into());
        }
    }

    // ---- duration: strongest false-positive filter ----------------------
    match (want_len > 0.0, cand.length) {
        (true, Some(length)) if length > 0.0 => {
            let drift = (length - want_len).abs();
            if drift <= 2.0 {
                score += 0.22;
                cand.reasons.push(format!("+{drift:.0}s"));
            } else if drift <= 4.0 {
                score += 0.16;
            } else if drift <= 8.0 {
                score += 0.06;
                cand.reasons.push(format!("~{drift:.0}s"));
            } else if drift <= 20.0 {
                score -= 0.10;
            } else {
                score -= 0.45;
                cand.reasons.push(format!("!{drift:.0}s"));
            }
        }
        (true, _) => score -= 0.05,
        _ => {}
    }

    // ---- format ---------------------------------------------------------
    if cand.lossless() {
        score += 0.09;
        if cand.ext == ".flac" {
            score += 0.02;
        }
        if cand.bit_depth.unwrap_or(16) > 16 {
            score += 0.05;
            cand.reasons
                .push(format!("hires{}", cand.bit_depth.unwrap_or(0)));
        }
    } else {
        score -= 0.22;
        cand.reasons.push("lossy".into());
    }

    // ---- peer availability ----------------------------------------------
    if !cand.slots_free {
        score -= 0.08;
        cand.reasons.push("queued-slot".into());
    }
    if cand.queue_length > 25 {
        score -= 0.06;
        cand.reasons.push(format!("q{}", cand.queue_length));
    }

    cand.score = score.clamp(0.0, 1.0);
}

/// Flatten slskd responses into scored, ranked candidates.
pub fn collect(responses: &[SearchResponse], track: &Track) -> Vec<Candidate> {
    let mut out = Vec::new();
    for resp in responses {
        for file in &resp.files {
            let filename = &file.filename;
            let ext_source = if file.extension.is_empty() {
                filename.rsplit('.').next().unwrap_or("")
            } else {
                &file.extension
            };
            let ext = format!(".{}", ext_source.trim_start_matches('.').to_lowercase());
            if !LOSSLESS_EXT.contains(&ext.as_str()) && !LOSSY_EXT.contains(&ext.as_str()) {
                continue;
            }
            if file.is_locked {
                continue;
            }

            let parts: Vec<&str> = filename.split(['\\', '/']).collect();
            let base = parts.last().copied().unwrap_or("");
            let folder = parts[..parts.len().saturating_sub(1)].join(" ");
            let name_no_ext = strip_audio_ext(base);
            let name_n = fold(name_no_ext);
            let folder_n = fold(&folder);

            let mut cand = Candidate {
                username: resp.username.clone(),
                filename: filename.clone(),
                size: file.size,
                ext,
                bit_depth: file.bit_depth,
                sample_rate: file.sample_rate,
                length: file.length,
                slots_free: resp.slots_free,
                upload_speed: resp.speed,
                queue_length: resp.queue,
                score: 0.0,
                reasons: Vec::new(),
            };
            score_candidate(track, &mut cand, &name_n, &folder_n);
            out.push(cand);
        }
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.lossless().cmp(&a.lossless()))
            .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
            .then_with(|| a.queue_length.cmp(&b.queue_length))
    });
    out
}

fn strip_audio_ext(name: &str) -> &str {
    let lower = name.to_lowercase();
    for ext in [
        ".flac", ".mp3", ".wav", ".m4a", ".aac", ".ogg", ".opus", ".ape", ".alac", ".aiff", ".aif",
        ".wv", ".tta", ".shn", ".dsf", ".dff", ".wma", ".mpc",
    ] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// Strict name match used by the free-source providers. Extra words are
/// penalised so archival junk cannot match a short title.
pub fn name_match(want: &str, got: &str) -> f64 {
    let w = fold(want);
    let g = fold(got);
    if w.is_empty() || g.is_empty() {
        return 0.0;
    }
    let mut base = token_set_ratio(&w, &g) / 100.0;
    if g.contains(&w) {
        let extra = g.split_whitespace().count() as i64 - w.split_whitespace().count() as i64;
        if extra >= 3 {
            base *= 0.55;
        } else if extra == 2 {
            base *= 0.8;
        }
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acquisition::identity::Track;

    fn resp(user: &str, files: &[(&str, i64, f64, i32, i32)]) -> SearchResponse {
        SearchResponse {
            username: user.into(),
            slots_free: true,
            speed: 1_000_000,
            queue: 0,
            files: files
                .iter()
                .map(
                    |(filename, size, length, bit_depth, sample_rate)| SearchFile {
                        filename: filename.to_string(),
                        size: *size,
                        extension: String::new(),
                        is_locked: false,
                        bit_depth: Some(*bit_depth).filter(|b| *b > 0),
                        sample_rate: Some(*sample_rate).filter(|s| *s > 0),
                        length: Some(*length),
                    },
                )
                .collect(),
        }
    }

    // 1. The decoy trap: 'Schwarz' must not resolve to 'Schwarz wie der Tod'.
    #[test]
    fn schwarz_decoy() {
        let track = Track {
            title: "Schwarz".into(),
            artist: "Stahlmann".into(),
            album: "Adamant".into(),
            duration: 190.0,
            ..Default::default()
        };
        let responses = vec![resp(
            "peer1",
            &[
                (
                    "music\\Stahlmann\\Adamant\\04 - Schwarz.flac",
                    25_000_000,
                    191.0,
                    16,
                    44100,
                ),
                (
                    "music\\Stahlmann\\Schwarz wie der Tod\\01 - Schwarz wie der Tod.flac",
                    30_000_000,
                    245.0,
                    16,
                    44100,
                ),
                (
                    "music\\Stahlmann\\Adamant\\01 - Schwarz.mp3",
                    8_000_000,
                    190.0,
                    0,
                    0,
                ),
            ],
        )];
        let cands = collect(&responses, &track);
        let best = &cands[0];
        assert_eq!(best.length, Some(191.0));
        assert_eq!(best.ext, ".flac");
        let decoy = cands
            .iter()
            .find(|c| c.filename.to_lowercase().contains("wie der tod"))
            .unwrap();
        assert!(
            decoy.score < best.score,
            "{} vs {}",
            decoy.score,
            best.score
        );
        assert!(decoy.score < 0.72, "{}", decoy.score);
        let mp3 = cands.iter().find(|c| c.ext == ".mp3").unwrap();
        assert!(mp3.score < best.score);
    }

    // 2. Right title, wrong artist must be rejected.
    #[test]
    fn artist_mismatch_rejected() {
        let track = Track {
            title: "Nass".into(),
            artist: "Till Lindemann".into(),
            album: "Zunge".into(),
            duration: 233.0,
            ..Default::default()
        };
        let responses = vec![resp(
            "p1",
            &[("music\\Rammstein\\Nass.flac", 20_000_000, 233.0, 16, 44100)],
        )];
        let cands = collect(&responses, &track);
        assert!(
            cands.is_empty() || cands[0].score < 0.72,
            "{:?}",
            cands.first().map(|c| c.score)
        );
    }

    // 3. Duration is the strongest filter.
    #[test]
    fn duration_gate() {
        let track = Track {
            title: "Gammelfleisch".into(),
            artist: "Völkerball".into(),
            album: "Völkerball".into(),
            duration: 248.0,
            ..Default::default()
        };
        let responses = vec![resp(
            "p1",
            &[
                (
                    "x\\Völkerball\\Völkerball\\01 Gammelfleisch.flac",
                    30_000_000,
                    248.0,
                    16,
                    44100,
                ),
                (
                    "x\\Völkerball\\Live\\01 Gammelfleisch.flac",
                    30_000_000,
                    420.0,
                    16,
                    44100,
                ),
            ],
        )];
        let cands = collect(&responses, &track);
        let good = cands.iter().find(|c| c.length == Some(248.0)).unwrap();
        let bad = cands.iter().find(|c| c.length == Some(420.0)).unwrap();
        assert!(good.score > bad.score, "{} vs {}", good.score, bad.score);
        assert!(bad.score < 0.72, "{}", bad.score);
    }

    // 4. Hi-res preferred within the same tier.
    #[test]
    fn hires_preferred_within_tier() {
        let track = Track {
            title: "Nass".into(),
            artist: "Till Lindemann".into(),
            album: "Zunge".into(),
            duration: 233.0,
            ..Default::default()
        };
        let responses = vec![resp(
            "p1",
            &[
                ("y\\Zunge\\02 Nass.flac", 60_000_000, 233.0, 24, 96000),
                ("y\\Zunge\\02 Nass.flac", 20_000_000, 233.0, 16, 44100),
            ],
        )];
        let cands = collect(&responses, &track);
        assert_eq!(cands[0].bit_depth, Some(24));
        assert_eq!(cands[0].sample_rate, Some(96000));
    }

    // 5. Locked files are ignored.
    #[test]
    fn locked_files_ignored() {
        let track = Track {
            title: "Schwarz".into(),
            artist: "Stahlmann".into(),
            duration: 190.0,
            ..Default::default()
        };
        let mut locked = resp("p", &[("a\\Schwarz.flac", 1000, 190.0, 16, 44100)]);
        locked.files[0].is_locked = true;
        assert!(collect(&[locked], &track).is_empty());
    }

    // 6. The archive.org positional bug: scoring must reject unrelated titles.
    #[test]
    fn archive_name_match() {
        assert!(name_match("Schwarz", "04 - Schwarz") > 0.9);
        assert!(name_match("Schwarz", "Stahlmann - Schwarz") > 0.85);
        assert!(
            name_match("Schwarz", "09 berggasse 14 schwarz emma de") < 0.7,
            "{}",
            name_match("Schwarz", "09 berggasse 14 schwarz emma de")
        );
    }

    // 7. Non-audio extensions never become candidates.
    #[test]
    fn non_audio_ignored() {
        let track = Track {
            title: "X".into(),
            duration: 100.0,
            ..Default::default()
        };
        let r = resp("p", &[("a\\X.txt", 10, 100.0, 16, 44100)]);
        assert!(collect(&[r], &track).is_empty());
    }
}
