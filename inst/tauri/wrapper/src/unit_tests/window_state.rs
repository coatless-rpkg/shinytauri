use super::*;
use serde_json::json;

/// A window of 800 by 600 at 10, 20.
const STATE: State = State {
    x: 10,
    y: 20,
    width: 800.0,
    height: 600.0,
    maximized: false,
};

/// A work area below a 25 pixel menu bar, at scale 1.
const AREA: Rect = Rect {
    x: 0,
    y: 25,
    width: 1920,
    height: 1055,
};

/// A normal window of 800 by 600 at `x`, 20.
fn seen(x: i32) -> Observed {
    Observed {
        x,
        y: 20,
        width: 800.0,
        height: 600.0,
        minimized: false,
        maximized: false,
    }
}

/// A new folder, and the path of a state file in a folder in it that is
/// not there yet.
fn state_file() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = path(dir.path(), "app");
    (dir, path)
}

/// A saver for `path` with nothing written before, on the test's runtime.
fn saver(path: &Path) -> Arc<Saver> {
    Saver::new(path.to_path_buf(), None, tokio::runtime::Handle::current())
}

async fn sleep_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[test]
fn the_file_is_beside_the_apps_preferences() {
    assert_eq!(
        path(Path::new("/h"), "app"),
        Path::new("/h/.shinytauri/apps/app/window-state.json")
    );
}

#[test]
fn the_file_has_upstreams_shape() {
    assert_eq!(
        serde_json::to_value(STATE).unwrap(),
        json!({
            "bounds": {"x": 10, "y": 20, "width": 800.0, "height": 600.0},
            "isMaximized": false
        })
    );
}

#[test]
fn a_saved_state_loads_again() {
    let (_dir, path) = state_file();
    assert_eq!(load(&path), None);
    let state = State {
        x: -1400,
        maximized: true,
        ..STATE
    };
    save(&path, &state).unwrap();
    assert_eq!(load(&path), Some(state));
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["window-state.json"]);
}

#[test]
fn a_state_with_wrong_types_is_none() {
    let (_dir, path) = state_file();
    save(&path, &STATE).unwrap();
    for text in [
        r#"{"bounds":{"x":"10","y":20,"width":800,"height":600},"isMaximized":false}"#,
        r#"{"isMaximized":false}"#,
        r#"{"bounds":{"x":10,"y":20,"width":50,"height":600},"isMaximized":false}"#,
        r#"{"bounds":{"x":10,"y":20,"width":800,"height":1e300},"isMaximized":false}"#,
        r#"{"bounds":{"x":10,"y":20,"width":1e999,"height":600},"isMaximized":false}"#,
        r#"{"bounds":{"x":99999999999,"y":20,"width":800,"height":600},"isMaximized":false}"#,
        "not JSON",
        "",
    ] {
        std::fs::write(&path, text).unwrap();
        assert_eq!(load(&path), None, "{text}");
    }
    // The smallest and the largest size a file may give.
    for (width, height) in [(100, 100_000), (100_000, 100)] {
        let text = format!(
            r#"{{"bounds":{{"x":10,"y":20,"width":{width},"height":{height}}},"isMaximized":false}}"#
        );
        std::fs::write(&path, text).unwrap();
        assert!(load(&path).is_some(), "{width} by {height}");
    }
}

#[test]
fn one_pixel_of_overlap_is_on_screen() {
    let at = |x, y| {
        let saved = Rect {
            x,
            y,
            width: 800,
            height: 600,
        };
        on_screen(&saved, &[AREA])
    };
    assert!(at(AREA.x + AREA.width - 1, 100));
    assert!(!at(AREA.x + AREA.width, 100));
    assert!(at(AREA.x - 799, 100));
    assert!(!at(AREA.x - 800, 100));
    assert!(at(100, AREA.y + AREA.height - 1));
    assert!(!at(100, AREA.y + AREA.height));
    assert!(at(100, AREA.y - 599));
    assert!(!at(100, AREA.y - 600));
    // Numbers at the end of the range do not overflow.
    assert!(!at(i32::MAX, i32::MAX));
    assert!(!at(i32::MIN, i32::MIN));
    // Any one screen is enough; none is not.
    let saved = Rect { x: 2000, ..AREA };
    let right = Rect { x: 1920, ..AREA };
    assert!(on_screen(&saved, &[AREA, right]));
    assert!(!on_screen(&saved, &[]));
}

#[test]
fn a_state_on_a_screen_is_restored() {
    assert_eq!(
        placement(Some(&STATE), &WindowSize::default(), &[(AREA, 1.0)]),
        Placement {
            width: 800.0,
            height: 600.0,
            position: Some((10, 20)),
            scale: 1.0,
            maximized: false,
            line: "window state: restored",
        }
    );
}

/// The inner size is logical, so a screen at scale 2 sees a window
/// twice as large; the place goes with the scale of its own screen.
#[test]
fn the_size_is_scaled_by_the_screens_factor() {
    let state = State { x: -1500, ..STATE };
    let placed = |scale| placement(Some(&state), &WindowSize::default(), &[(AREA, scale)]);
    assert_eq!(placed(1.0).position, None);
    assert_eq!(placed(2.0).position, Some((-1500, 20)));
    assert_eq!(placed(2.0).scale, 2.0);
    // The saved place is on the second screen only, which names the
    // scale.
    let left = Rect { x: -1920, ..AREA };
    let placed = placement(
        Some(&state),
        &WindowSize::default(),
        &[(AREA, 1.0), (left, 1.5)],
    );
    assert_eq!((placed.position, placed.scale), (Some((-1500, 20)), 1.5));
}

#[test]
fn a_state_off_every_work_area_is_centered() {
    let state = State { x: 5000, ..STATE };
    for monitors in [&[(AREA, 1.0)][..], &[]] {
        let placed = placement(Some(&state), &WindowSize::default(), monitors);
        assert_eq!(placed.position, None);
        assert_eq!((placed.width, placed.height), (800.0, 600.0));
        assert_eq!(placed.line, "window state: off screen");
    }
}

#[test]
fn no_state_takes_the_settings_size_centered() {
    let size = WindowSize {
        width: 1000.0,
        height: 700.0,
    };
    let placed = placement(None, &size, &[(AREA, 1.0)]);
    assert_eq!((placed.width, placed.height), (1000.0, 700.0));
    assert_eq!(placed.position, None);
    assert!(!placed.maximized);
    assert_eq!(placed.line, "window state: none");
}

#[test]
fn a_maximized_state_maximizes() {
    for x in [10, 5000] {
        let state = State {
            x,
            maximized: true,
            ..STATE
        };
        let placed = placement(Some(&state), &WindowSize::default(), &[(AREA, 1.0)]);
        assert!(placed.maximized, "at {x}");
    }
}

#[test]
fn a_normal_window_saves_what_it_is() {
    assert_eq!(next_state(None, &seen(10)), Some(STATE));
    let prev = State {
        x: 500,
        maximized: true,
        ..STATE
    };
    assert_eq!(next_state(Some(&prev), &seen(10)), Some(STATE));
}

#[test]
fn a_minimized_window_saves_nothing() {
    let now = Observed {
        minimized: true,
        ..seen(-32000)
    };
    assert_eq!(next_state(None, &now), None);
    assert_eq!(next_state(Some(&STATE), &now), None);
}

#[test]
fn a_maximized_window_keeps_its_normal_bounds() {
    let now = Observed {
        width: 1920.0,
        height: 1055.0,
        maximized: true,
        ..seen(0)
    };
    assert_eq!(
        next_state(Some(&STATE), &now),
        Some(State {
            maximized: true,
            ..STATE
        })
    );
    // With no normal bounds yet, upstream's: the maximized window's.
    assert_eq!(
        next_state(None, &now),
        Some(State {
            x: 0,
            y: 20,
            width: 1920.0,
            height: 1055.0,
            maximized: true,
        })
    );
}

#[tokio::test(start_paused = true)]
async fn the_save_waits_400_ms_after_the_last_move() {
    assert_eq!(SAVE_AFTER, Duration::from_millis(400));
    let (_dir, path) = state_file();
    let saver = saver(&path);
    saver.touch(seen(1));
    sleep_ms(300).await;
    saver.touch(seen(10));
    // 699 ms: the first touch's 400 ms have passed, the second's not.
    sleep_ms(399).await;
    assert!(!path.exists());
    sleep_ms(2).await;
    assert_eq!(load(&path), Some(STATE));
    // Written once: nothing comes after it.
    std::fs::remove_file(&path).unwrap();
    sleep_ms(2000).await;
    assert!(!path.exists());
}

/// The last written state is the one whose bounds a maximized window
/// keeps.
#[tokio::test(start_paused = true)]
async fn a_later_maximize_keeps_the_written_bounds() {
    let (_dir, path) = state_file();
    let saver = saver(&path);
    saver.touch(seen(10));
    sleep_ms(500).await;
    saver.touch(Observed {
        maximized: true,
        ..seen(0)
    });
    sleep_ms(500).await;
    let maximized = State {
        maximized: true,
        ..STATE
    };
    assert_eq!(load(&path), Some(maximized));
}

#[tokio::test(start_paused = true)]
async fn flush_after_a_touch_writes_at_once() {
    let (_dir, path) = state_file();
    let saver = saver(&path);
    saver.touch(seen(10));
    saver.flush();
    assert_eq!(load(&path), Some(STATE));
    std::fs::remove_file(&path).unwrap();
    saver.flush();
    sleep_ms(2000).await;
    assert!(!path.exists());
}

#[tokio::test]
async fn flush_with_nothing_pending_writes_nothing() {
    let (_dir, path) = state_file();
    saver(&path).flush();
    assert!(!path.exists());
}

/// A failed write is a debug line, and the next one still runs.
#[tokio::test]
async fn a_failed_write_is_only_a_debug_line() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the app's folder should be.
    let blocked = dir.path().join("blocked");
    std::fs::write(&blocked, "").unwrap();
    let path = blocked.join("window-state.json");
    let watch = debug::watch_log();
    let saver = saver(&path);
    saver.touch(seen(10));
    saver.flush();
    let start = format!("DEBUG Could not save the window state {}: ", path.display());
    assert!(watch.lines().iter().any(|line| line.starts_with(&start)));
    std::fs::remove_file(&blocked).unwrap();
    saver.touch(seen(10));
    saver.flush();
    assert_eq!(load(&path), Some(STATE));
}
