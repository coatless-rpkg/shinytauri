//! Dotted version numbers: comparing them, and finding one in text.

use std::cmp::Ordering;

/// Compare two dotted versions part by part, as numbers. A missing or
/// non-numeric part counts as 0, so `4.6` equals `4.6.0` and `4.x` equals
/// `4.0`, as in shinyelectron's `compareVersions`.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let mut a_parts = a.split('.').map(part_value);
    let mut b_parts = b.split('.').map(part_value);
    loop {
        let (x, y) = match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            (x, y) => (x.unwrap_or(0), y.unwrap_or(0)),
        };
        if x != y {
            return x.cmp(&y);
        }
    }
}

/// Whether `version` is `minimum` or later.
pub fn meets_minimum(version: &str, minimum: &str) -> bool {
    compare_versions(version, minimum) != Ordering::Less
}

/// The first version in `text`: the first match of `\d+\.\d+(\.\d+)?`.
pub fn first_version(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        let major = digits_at(bytes, start);
        if major == 0 {
            start += 1;
            continue;
        }
        let mut end = start + major;
        if let Some(minor) = dot_and_digits_at(bytes, end) {
            end += minor;
            if let Some(patch) = dot_and_digits_at(bytes, end) {
                end += patch;
            }
            return Some(text[start..end].to_string());
        }
        // A later start in the same run of digits reaches the same end.
        start = end;
    }
    None
}

fn part_value(part: &str) -> u64 {
    part.parse().unwrap_or(0)
}

/// The number of ASCII digits starting at `at`.
fn digits_at(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count()
}

/// The length of `.` plus at least one digit starting at `at`, if there.
fn dot_and_digits_at(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'.') {
        return None;
    }
    match digits_at(bytes, at + 1) {
        0 => None,
        n => Some(1 + n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_parts_as_numbers() {
        assert_eq!(compare_versions("4.10.0", "4.9.1"), Ordering::Greater);
        assert_eq!(compare_versions("4.9.1", "4.10.0"), Ordering::Less);
        assert_eq!(compare_versions("4.6", "4.6.0"), Ordering::Equal);
        assert_eq!(compare_versions("4.x", "4.0"), Ordering::Equal);
        assert_eq!(compare_versions("4.5-arm64", "4.0"), Ordering::Equal);
    }

    #[test]
    fn meets_minimum_includes_the_minimum() {
        assert!(meets_minimum("4.4.0", "4.4.0") && !meets_minimum("4.3.3", "4.4.0"));
        assert!(meets_minimum("4.10", "4.4.0"));
    }

    #[test]
    fn finds_the_first_version() {
        assert_eq!(
            first_version("R version 4.6.2 (2026-10-29)").as_deref(),
            Some("4.6.2")
        );
        assert_eq!(first_version("4.6").as_deref(), Some("4.6"));
        assert_eq!(first_version("no digits"), None);
    }

    #[test]
    fn first_version_follows_the_pattern_at_the_edges() {
        assert_eq!(first_version("1.2.3.4").as_deref(), Some("1.2.3"));
        assert_eq!(first_version("12. 3x 10.5.").as_deref(), Some("10.5"));
        assert_eq!(first_version("v4.6-1").as_deref(), Some("4.6"));
        assert_eq!(first_version("4. 6"), None);
        assert_eq!(first_version("2026"), None);
    }
}
