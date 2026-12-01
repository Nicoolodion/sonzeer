//! Fuzzy string metrics used by acquisition scoring.
//!
//! The PoC used RapidFuzz's `token_set_ratio` and `partial_ratio`. These are
//! reimplemented on top of an Indel distance so the port keeps the same
//! behaviour without a native dependency.

use std::collections::BTreeSet;

/// Normalised Indel similarity in `0..=100` (RapidFuzz's `fuzz.ratio`).
pub fn indel_ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 100.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let dist = indel_distance(&a, &b);
    100.0 * (1.0 - dist as f64 / (a.len() + b.len()) as f64)
}

fn indel_distance(a: &[char], b: &[char]) -> usize {
    // Only insertions and deletions; substitution costs two operations.
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 2 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn sorted_join(set: &BTreeSet<&str>) -> String {
    set.iter().copied().collect::<Vec<_>>().join(" ")
}

/// RapidFuzz-compatible token set ratio.
pub fn token_set_ratio(a: &str, b: &str) -> f64 {
    let ta: BTreeSet<&str> = a.split_whitespace().filter(|s| !s.is_empty()).collect();
    let tb: BTreeSet<&str> = b.split_whitespace().filter(|s| !s.is_empty()).collect();
    if ta.is_empty() && tb.is_empty() {
        return 100.0;
    }
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter: BTreeSet<&str> = ta.intersection(&tb).copied().collect();
    let diff_a: BTreeSet<&str> = ta.difference(&tb).copied().collect();
    let diff_b: BTreeSet<&str> = tb.difference(&ta).copied().collect();

    let inter_s = sorted_join(&inter);
    let mut a_plus = inter.clone();
    a_plus.extend(diff_a);
    let mut b_plus = inter.clone();
    b_plus.extend(diff_b);
    let a_plus_s = sorted_join(&a_plus);
    let b_plus_s = sorted_join(&b_plus);

    let s1 = indel_ratio(&inter_s, &a_plus_s);
    let s2 = indel_ratio(&inter_s, &b_plus_s);
    let s3 = indel_ratio(&a_plus_s, &b_plus_s);
    s1.max(s2).max(s3)
}

/// Sliding-window best match of the shorter string inside the longer one.
pub fn partial_ratio(a: &str, b: &str) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let (short, long) = if a.chars().count() <= b.chars().count() {
        (a, b)
    } else {
        (b, a)
    };
    let short_chars: Vec<char> = short.chars().collect();
    let long_chars: Vec<char> = long.chars().collect();
    if short_chars.len() == long_chars.len() {
        return indel_ratio(short, long);
    }
    let mut best = 0.0f64;
    for start in 0..=(long_chars.len() - short_chars.len()) {
        let window: String = long_chars[start..start + short_chars.len()]
            .iter()
            .collect();
        let score = indel_ratio(short, &window);
        if score > best {
            best = score;
        }
        if best >= 100.0 {
            break;
        }
    }
    // Also compare against the whole long string, which handles cases where
    // the extra characters are interleaved rather than contiguous.
    best.max(indel_ratio(short, long))
}

pub fn token_sort_ratio(a: &str, b: &str) -> f64 {
    let mut ta: Vec<&str> = a.split_whitespace().collect();
    let mut tb: Vec<&str> = b.split_whitespace().collect();
    ta.sort_unstable();
    tb.sort_unstable();
    indel_ratio(&ta.join(" "), &tb.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_strings_score_full() {
        assert_eq!(indel_ratio("abc", "abc"), 100.0);
        assert_eq!(token_set_ratio("a b", "a b"), 100.0);
        assert_eq!(partial_ratio("abc", "abc"), 100.0);
    }

    #[test]
    fn token_set_ignores_order_and_extras() {
        assert!(token_set_ratio("schwarz", "schwarz stahlmann") > 95.0);
        assert!(token_set_ratio("stahlmann schwarz", "schwarz") > 95.0);
        // A subset scores 100; the title scoring applies a longer-title
        // penalty on top of this (see scoring.rs).
        assert_eq!(token_set_ratio("schwarz", "schwarz wie der tod"), 100.0);
    }

    #[test]
    fn partial_matches_substring() {
        assert!(partial_ratio("stahlmann", "music stahlmann adamant") > 95.0);
        assert!(partial_ratio("stahlmann", "till lindemann") < 90.0);
    }
}
