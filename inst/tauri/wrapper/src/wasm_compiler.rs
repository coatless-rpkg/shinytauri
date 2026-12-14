//! Keeps WebKitGTK before 2.52 from spoiling the memory of WebAssembly.
//!
//! With 2.50.4, which Ubuntu 22.04 has and which an AppImage built there
//! carries, about a third of shinylive's starts with ggplot2 fail at a random
//! place, with "byte code version mismatch" or "Out of bounds memory access".
//! None of 75 did when the code waits while WebKit compiles, nor any of 10
//! with 2.52.6. The page's process takes its settings from the environment.
//! The setting holds for all JavaScript, so a page of any strategy can start a
//! little slower there.

/// WebKit's variable for its setting `useConcurrentJIT`.
#[cfg(target_os = "linux")]
const SETTING: &str = "JSC_useConcurrentJIT";

/// Whether the WebKitGTK of this version, such as "2.50.4", is an older one.
/// One that cannot be read is taken for a new one.
#[cfg(any(target_os = "linux", test))]
fn is_old(version: &str) -> bool {
    let mut parts = version.split('.').map(str::parse::<u32>);
    matches!(
        (parts.next(), parts.next()),
        (Some(Ok(major)), Some(Ok(minor))) if (major, minor) < (2, 52)
    )
}

/// Has the code wait while an old WebKitGTK compiles, unless the person has
/// set the variable.
///
/// # Safety
///
/// No other thread may exist yet, as for `std::env::set_var`.
#[cfg(target_os = "linux")]
pub unsafe fn wait_for_an_old_compiler() {
    let old = tauri::webview_version().is_ok_and(|version| is_old(&version));
    if old && std::env::var_os(SETTING).is_none() {
        // SAFETY: the caller promises that this is the only thread.
        unsafe { std::env::set_var(SETTING, "0") };
    }
}

#[cfg(test)]
mod tests {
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
}
