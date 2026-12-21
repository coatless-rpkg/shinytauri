use super::*;

#[test]
fn pinned_values() {
    assert_eq!(BIOC_CONFIG_URL, "https://bioconductor.org/config.yaml");
    assert_eq!(BIOC_FETCH_LIMIT, Duration::from_secs(10));
    assert_eq!(BIOC_CONFIG_MAX_BYTES, 1_048_576);
}
