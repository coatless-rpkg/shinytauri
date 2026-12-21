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
