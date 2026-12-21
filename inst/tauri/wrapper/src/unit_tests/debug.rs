use super::*;

#[test]
fn debug_flag_accepts_1_and_true_only() {
    assert!(debug_enabled_from(Some("1")) && debug_enabled_from(Some("true")));
    for v in [Some("TRUE"), Some("0"), Some(""), None] {
        assert!(!debug_enabled_from(v));
    }
}

#[test]
fn log_line_uses_iso_time_and_level() {
    let at = UNIX_EPOCH + Duration::from_secs(1_796_428_800);
    assert_eq!(
        log_line(Level::Info, "App starting", at),
        "[2026-12-05T00:00:00.000Z] [INFO] App starting"
    );
    let leap = UNIX_EPOCH + Duration::from_millis(951_782_400_005);
    assert_eq!(
        log_line(Level::Warn, "x", leap),
        "[2000-02-29T00:00:00.005Z] [WARN] x"
    );
}

/// Other tests may log while this one runs, so each line names this test's
/// own token.
#[test]
fn a_log_watch_sees_every_level_while_it_lives() {
    let token = crate::download::random_hex16();
    let watch = watch_log();
    log(Level::Warn, &format!("w-{token}"));
    debug(&format!("d-{token}"));
    let lines = watch.lines();
    for line in [format!("WARN w-{token}"), format!("DEBUG d-{token}")] {
        assert!(lines.contains(&line), "no {line:?} in {lines:?}");
    }

    drop(watch);
    debug(&format!("after-{token}"));
    let later = watch_log();
    let seen: Vec<String> = later
        .lines()
        .into_iter()
        .filter(|line| line.contains(&token))
        .collect();
    assert!(seen.is_empty(), "{seen:?}");
}

/// Lines at or above the threshold go to stderr and the file; a
/// DEBUG line goes to stderr only under `SHINYTAURI_DEBUG`, and never
/// to the file.
#[test]
fn routes_follow_the_threshold() {
    use Level::{Debug, Error, Info, Warn};
    let both = Route {
        stderr: true,
        file: true,
    };
    let neither = Route {
        stderr: false,
        file: false,
    };
    assert_eq!(route(Debug, Info, false), neither);
    assert_eq!(
        route(Debug, Info, true),
        Route {
            stderr: true,
            file: false
        }
    );
    for debug_on in [false, true] {
        assert_eq!(route(Info, Info, debug_on), both);
        assert_eq!(route(Info, Warn, debug_on), neither);
        assert_eq!(route(Error, Error, debug_on), both);
    }
    assert_eq!(threshold_for(Debug), Info);
    assert_eq!(threshold_for(Warn), Warn);
    for level in [Debug, Info, Warn, Error] {
        for debug_on in [false, true] {
            assert!(!route(Debug, threshold_for(level), debug_on).file);
        }
    }
}

#[test]
fn mark_line_names_the_step_and_the_time() {
    assert_eq!(
        mark_line("window_built", Duration::from_millis(1234), None),
        "mark window_built 1234ms"
    );
    assert_eq!(
        mark_line(
            "page_finished",
            Duration::from_millis(77),
            Some("http://127.0.0.1:5000/")
        ),
        "mark page_finished 77ms http://127.0.0.1:5000/"
    );
}
