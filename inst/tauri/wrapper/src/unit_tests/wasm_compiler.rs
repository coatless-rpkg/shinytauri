use super::*;

#[test]
fn only_webkitgtk_before_2_52_is_old() {
    for version in ["2.50.4", "2.51.90", "2.36.0", "1.10.2"] {
        assert!(is_old(version), "{version}");
    }
    for version in ["2.52.0", "2.52.6", "2.100.1", "3.0.0", "", "2", "x.y"] {
        assert!(!is_old(version), "{version}");
    }
}
