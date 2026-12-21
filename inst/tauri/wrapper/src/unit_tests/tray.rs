use super::*;
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::crash::crash_observer;
use crate::session::Session;
use crate::shell::LIFECYCLE_PAGE;
use crate::status::StatusLog;
use crate::urls::{NavPolicy, shell_page_url};

/// Upstream's texts, with `install_error` and `window_crashed` as
/// errors.
#[test]
fn every_phase_has_upstreams_text() {
    let starting = [
        Phase::RuntimeFound,
        Phase::RuntimeVersionsFound,
        Phase::DownloadingRuntime,
        Phase::AwaitingInstallConfirmation,
        Phase::PortConflict,
        Phase::StartingServer,
        Phase::StoppingServer,
        Phase::Cleanup,
        Phase::AppExit,
    ];
    let others = [
        (Phase::FindingRuntime, "Finding runtime..."),
        (Phase::CheckingPackages, "Checking packages..."),
        (Phase::InstallingPackages, "Installing packages..."),
        (Phase::InstallError, "Error"),
        (Phase::ServerReady, "Running"),
        (Phase::ServerCrashed, "Error"),
        (Phase::WindowCrashed, "Error"),
        (Phase::Error, "Error"),
        (Phase::ShuttingDown, "Shutting down..."),
    ];
    let table: Vec<_> = starting
        .map(|phase| (phase, "Starting..."))
        .into_iter()
        .chain(others)
        .collect();
    assert_eq!(table.len(), 18);
    for (phase, expected) in table {
        assert_eq!(text(phase), expected, "{phase:?}");
        assert_eq!(Texts::default().next(phase), Some(expected), "{phase:?}");
    }
}

/// Upstream says "Starting..." beside these two error screens.
#[test]
fn install_error_and_window_crashed_read_error() {
    let mut texts = Texts::default();
    for phase in [Phase::InstallError, Phase::WindowCrashed] {
        assert_eq!(texts.next(phase), Some("Error"), "{phase:?}");
    }
    assert_eq!(texts.next(Phase::ServerReady), Some("Running"));
}

/// Upstream goes back to "Starting..." at `stopping_server`.
#[test]
fn nothing_changes_after_shutting_down() {
    let mut texts = Texts::default();
    assert_eq!(texts.next(Phase::ServerReady), Some("Running"));
    assert_eq!(texts.next(Phase::ShuttingDown), Some("Shutting down..."));
    assert_eq!(texts.next(Phase::StoppingServer), None);
    assert_eq!(texts.next(Phase::AppExit), None);
}

/// In a suite, an app that was still starting can say that its server
/// runs after the quit has begun.
#[test]
fn a_server_that_still_starts_does_not_end_shutting_down() {
    let mut texts = Texts::default();
    texts.next(Phase::ShuttingDown);
    assert_eq!(texts.next(Phase::ServerReady), None);
    assert_eq!(texts.next(Phase::StoppingServer), None);
}

/// After an update that could not be installed the tray follows the app
/// again, also when its server does not come back, and only the newest
/// status is there to read.
#[test]
fn an_app_that_stays_open_is_followed_again() {
    let mut texts = Texts::default();
    let (feed, phases) = feed();
    let status = feed.observer(Arc::new(|_| {}));
    let mut push = |phase| {
        status(&Status::bare(phase));
        texts.hear(*phases.borrow())
    };
    assert_eq!(push(Phase::ShuttingDown), Some("Shutting down..."));
    assert_eq!(push(Phase::AppExit), None);
    feed.reopened();
    assert_eq!(push(Phase::Error), Some("Error"));
    assert_eq!(push(Phase::ServerReady), Some("Running"));
    assert_eq!(push(Phase::ShuttingDown), Some("Shutting down..."));
    assert_eq!(push(Phase::ServerReady), None);
}

/// With no server to stop, as after a crash or at a suite's launcher,
/// "Shutting down..." is the newest status. The tray then says what it
/// does before the first one.
#[test]
fn an_app_that_stays_open_with_no_server_is_not_shutting_down() {
    let mut texts = Texts::default();
    let (feed, phases) = feed();
    let status = feed.observer(Arc::new(|_| {}));
    status(&Status::bare(Phase::ShuttingDown));
    assert_eq!(texts.hear(*phases.borrow()), Some("Shutting down..."));
    feed.reopened();
    assert_eq!(texts.hear(*phases.borrow()), Some("Starting..."));
    status(&Status::bare(Phase::Error));
    assert_eq!(texts.hear(*phases.borrow()), Some("Error"));
}

/// The name is kept as written.
#[test]
fn the_tooltip_is_name_dash_text() {
    assert_eq!(tooltip("Demo", text(Phase::ServerReady)), "Demo - Running");
    assert_eq!(
        tooltip(r#"R&D "Zoë" \ 1"#, "Error"),
        r#"R&D "Zoë" \ 1 - Error"#
    );
}

#[test]
fn the_initial_tooltip_is_the_setting_or_the_name() {
    let mut settings = TraySettings::default();
    assert_eq!(initial_tooltip(&settings, "Demo"), "Demo");
    settings.tooltip = Some("My dashboard".to_owned());
    assert_eq!(initial_tooltip(&settings, "Demo"), "My dashboard");
}

#[test]
fn the_default_icon_is_upstreams() {
    let sum: String = Sha256::digest(DEFAULT_ICON)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        sum,
        "099564f7f1543ca63b1c02c7960b3bb889277c61cf383a4ea4abac23bae7aa8e"
    );
    assert_eq!(DEFAULT_ICON.len(), 187);
    #[cfg(feature = "tray")]
    {
        let (rgba, width, height) = decode_png(DEFAULT_ICON).expect("the icon decodes");
        assert_eq!((width, height, rgba.len()), (32, 32, 4096));
    }
}

/// An ICO, a JPEG or a cut PNG shows the default icon.
#[cfg(feature = "tray")]
#[test]
fn a_file_that_is_not_png_does_not_decode() {
    let ico = include_bytes!("../../icons/icon.ico");
    let jpeg = [0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F'];
    for bytes in [&b""[..], b"not an image", ico, &jpeg, &DEFAULT_ICON[..100]] {
        assert!(decode_png(bytes).is_none(), "{} bytes", bytes.len());
    }
}

/// Every kind of PNG gives RGBA, which the tray takes.
#[cfg(feature = "tray")]
#[test]
fn every_kind_of_png_decodes_to_rgba() {
    use png::{BitDepth, ColorType};

    let encode = |color, depth, data: &[u8]| {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 1, 1);
        encoder.set_color(color);
        encoder.set_depth(depth);
        if color == ColorType::Indexed {
            encoder.set_palette(vec![9, 8, 7]);
        }
        let mut writer = encoder.write_header().expect("the header");
        writer.write_image_data(data).expect("the pixels");
        drop(writer);
        file
    };
    for (color, depth, data, rgba) in [
        (
            ColorType::Grayscale,
            BitDepth::Eight,
            &[5][..],
            [5, 5, 5, 255],
        ),
        (
            ColorType::GrayscaleAlpha,
            BitDepth::Eight,
            &[5, 6],
            [5, 5, 5, 6],
        ),
        (ColorType::Indexed, BitDepth::Eight, &[0], [9, 8, 7, 255]),
        (ColorType::Rgb, BitDepth::Eight, &[1, 2, 3], [1, 2, 3, 255]),
        (
            ColorType::Rgba,
            BitDepth::Sixteen,
            &[1, 0, 2, 0, 3, 0, 4, 0],
            [1, 2, 3, 4],
        ),
    ] {
        assert_eq!(
            decode_png(&encode(color, depth, data)),
            Some((rgba.to_vec(), 1, 1)),
            "{color:?}"
        );
    }
}

/// The WARN, with Node's platform names.
#[test]
fn the_icon_warning_is_upstreams() {
    assert_eq!(
        unreadable_icon_line("tray.png", "macos"),
        "Cannot read the tray icon tray.png on darwin; showing the default icon"
    );
}

/// `libappindicator-sys-0.10.0/src/lib.rs:13-53`.
#[test]
fn the_library_names_follow_libappindicator_sys() {
    assert_eq!(
        LINUX_LIBRARIES,
        [
            "libayatana-appindicator3.so.1",
            "libappindicator3.so.1",
            "libayatana-appindicator3.so",
            "libappindicator3.so"
        ]
    );
}

/// The run's one observer calls the crash observer first, then
/// leaves the status for the tray, which may not be there yet.
#[test]
fn the_observer_feeds_the_tray_after_the_crash_observer() {
    crate::debug::set_quiet_stderr(true);
    let session = Session::new();
    let log = StatusLog::new();
    let pages = vec![shell_page_url(LIFECYCLE_PAGE, false)];
    let nav = Arc::new(Mutex::new(NavPolicy::new(pages, false)));
    let crash = crash_observer(Arc::clone(&session), Arc::downgrade(&log), nav, None);
    let (feed, phases) = feed();
    let held = phases.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let before = Arc::clone(&seen);
    log.set_observer(feed.observer(Arc::new(move |status| {
        crash(status);
        before.lock().unwrap().push(held.borrow().phase);
    })));
    assert_eq!(phases.borrow().phase, None);

    log.push(Status::bare(Phase::StartingServer));
    log.push(Status::bare(Phase::ServerReady));

    assert!(session.server_running());
    assert_eq!(phases.borrow().phase, Some(Phase::ServerReady));
    assert_eq!(*seen.lock().unwrap(), [None, Some(Phase::StartingServer)]);
}
