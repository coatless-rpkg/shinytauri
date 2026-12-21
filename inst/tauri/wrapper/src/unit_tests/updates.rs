use std::collections::VecDeque;

use tokio::sync::Semaphore;
use tokio::time::Instant;

use super::*;

const BOTH: [bool; 2] = [false, true];

/// A feed, a user and an installer that do what a test says, and note
/// what they were asked.
#[derive(Default)]
struct Fake {
    checks: Mutex<VecDeque<Result<Option<String>, String>>>,
    downloads: Mutex<VecDeque<Result<Vec<u8>, String>>>,
    /// The buttons the user takes, in order; going ahead after the last.
    answers: Mutex<VecDeque<bool>>,
    handovers: Mutex<VecDeque<Handover>>,
    seen: Mutex<Vec<String>>,
    /// What waits until the test lets it go on.
    slow_check: Option<Semaphore>,
    slow_download: Option<Semaphore>,
    slow_answer: Option<Semaphore>,
    /// Whether something else has replaced the app.
    replaced: bool,
}

impl Fake {
    fn note(&self, what: impl Into<String>) {
        lock(&self.seen).push(what.into());
    }
}

async fn pass(gate: Option<&Semaphore>) {
    if let Some(gate) = gate {
        gate.acquire().await.expect("the gate is open").forget();
    }
}

impl Outside for Fake {
    type Update = String;

    fn version(update: &String) -> &str {
        update
    }

    async fn check(&self) -> Result<Option<String>, String> {
        self.note("check");
        pass(self.slow_check.as_ref()).await;
        lock(&self.checks).pop_front().unwrap_or(Ok(None))
    }

    async fn download(&self, update: &String) -> Result<Vec<u8>, String> {
        self.note(format!("download {update}"));
        pass(self.slow_download.as_ref()).await;
        lock(&self.downloads)
            .pop_front()
            .unwrap_or_else(|| Ok(update.clone().into_bytes()))
    }

    async fn ask(&self, dialog: Dialog) -> bool {
        self.note(format!("ask {}", dialog.message));
        pass(self.slow_answer.as_ref()).await;
        lock(&self.answers).pop_front().unwrap_or(true)
    }

    async fn hand_over(&self, ready: Arc<Ready<String>>) -> Handover {
        self.note(format!("hand over {}", ready.update));
        lock(&self.handovers)
            .pop_front()
            .unwrap_or(Handover::Restarting)
    }

    fn recover(&self) {
        self.note("recover");
    }

    fn replaced(&self) -> bool {
        self.replaced
    }
}

const READY: &str = "ask A new version has been downloaded. Restart now to apply the update?";
const FAILED: &str = "ask The update could not be installed.";

const ON_REQUEST: UpdateSettings = UpdateSettings {
    check_on_startup: true,
    auto_download: false,
    auto_install: false,
};
const BY_ITSELF: UpdateSettings = UpdateSettings {
    check_on_startup: true,
    auto_download: true,
    auto_install: true,
};

/// Updates of an installed app at version 1.0.0.
fn updates(outside: Fake, settings: UpdateSettings) -> Arc<Updates<Fake>> {
    updates_in(outside, settings, Running::Installed)
}

fn updates_in(outside: Fake, settings: UpdateSettings, running: Running) -> Arc<Updates<Fake>> {
    debug::set_quiet_stderr(true);
    Arc::new(Updates::new(outside, settings, running, "1.0.0".to_owned()))
}

/// A feed whose checks find these versions, in order.
fn offering(versions: &[&str]) -> Fake {
    let checks = versions
        .iter()
        .map(|version| Ok(Some((*version).to_owned())))
        .collect();
    Fake {
        checks: Mutex::new(checks),
        ..Fake::default()
    }
}

impl Updates<Fake> {
    /// What has happened since the last look.
    fn seen(&self) -> Vec<String> {
        std::mem::take(&mut lock(&self.outside.seen))
    }

    /// The update a quit installs.
    fn quit(&self) -> Option<String> {
        self.take_for_quit().map(|ready| ready.update.clone())
    }
}

/// Runs the other tasks until each of them waits.
async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

/// A feed counts only in a cargo output folder, and nothing there is
/// ever installed over.
#[test]
fn only_an_installed_copy_installs() {
    for packaged in BOTH {
        assert_eq!(Running::of(true, true, packaged), Running::Rehearsal);
        assert_eq!(Running::of(true, false, packaged), Running::NotInstalled);
    }
    for feed in BOTH {
        assert_eq!(Running::of(false, feed, true), Running::Installed);
        assert_eq!(Running::of(false, feed, false), Running::NotInstalled);
    }
    for (running, checks, installs) in [
        (Running::Installed, true, true),
        (Running::Rehearsal, true, false),
        (Running::NotInstalled, false, false),
    ] {
        assert_eq!(running.may_check(), checks, "{running:?}");
        assert_eq!(running.may_install(), installs, "{running:?}");
    }
}

/// shinyelectron's words, kinds and buttons.
#[test]
fn the_dialogs_say_what_upstreams_say() {
    let check = "Check for Updates";
    #[rustfmt::skip]
        let table = [
            (Dialog::check_failed("no route"), Kind::Warning, check,
             "Could not check for updates", "no route", "OK", None),
            (Dialog::not_installed(), Kind::Info, check,
             "Updates work only in the installed app",
             "This copy was not installed from a release, so it cannot check for updates.",
             "OK", None),
            (Dialog::up_to_date("1.0.0"), Kind::Info, check,
             "You are up to date", "Version 1.0.0 is the latest version.", "OK", None),
            (Dialog::downloading("1.1.0"), Kind::Info, check,
             "Version 1.1.0 is downloading",
             "You will be asked to restart when it is ready.", "OK", None),
            (Dialog::available("1.1.0", "1.0.0"), Kind::Info, check,
             "Version 1.1.0 is available", "You have version 1.0.0.",
             "Download", Some("Later")),
            (Dialog::download_failed("cut"), Kind::Warning, check,
             "Could not download the update", "cut", "OK", None),
            (Dialog::ready(), Kind::Info, "Update Ready",
             "A new version has been downloaded. Restart now to apply the update?", "",
             "Restart", Some("Later")),
            (Dialog::install_failed("no room"), Kind::Error, "Update Failed",
             "The update could not be installed.",
             "no room\n\nPlease restart the app manually.", "OK", None),
        ];
    for (dialog, kind, title, message, detail, accept, decline) in table {
        let expected = Dialog {
            kind,
            title,
            message: message.to_owned(),
            detail: detail.to_owned(),
            accept,
            decline,
        };
        assert_eq!(dialog, expected);
    }
}

/// Windows has a caption to put the title in. Elsewhere the title's place
/// is the bold text, so there the message takes it when there is a
/// detail to go under it.
#[test]
fn each_system_shows_the_message_and_its_detail() {
    let dialog = Dialog::up_to_date("1.0.0");
    let (title, text) = dialog.texts(Os::Windows);
    assert_eq!(title, "Check for Updates");
    assert_eq!(
        text,
        "You are up to date\n\nVersion 1.0.0 is the latest version."
    );
    for os in [Os::Mac, Os::Linux] {
        let (title, text) = dialog.texts(os);
        assert_eq!(title, "You are up to date", "{os:?}");
        assert_eq!(text, "Version 1.0.0 is the latest version.", "{os:?}");
    }
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let (title, text) = Dialog::ready().texts(os);
        assert_eq!(title, "Update Ready", "{os:?}");
        assert_eq!(text, Dialog::ready().message, "{os:?}");
    }
}

/// macOS and Windows give the pressed button's label, Linux its slot.
/// Escape and the close button are Later.
#[test]
fn only_the_first_button_goes_ahead() {
    let custom = |label: &str| MessageDialogResult::Custom(label.to_owned());
    let dialog = Dialog::available("1.1.0", "1.0.0");
    assert!(matches!(
        dialog.buttons(),
        MessageButtons::OkCancelCustom(first, second)
            if first == "Download" && second == "Later"
    ));
    assert!(dialog.accepted(&custom("Download")));
    assert!(dialog.accepted(&MessageDialogResult::Ok));
    for other in [
        custom("Later"),
        custom("Restart"),
        custom(""),
        MessageDialogResult::Cancel,
        MessageDialogResult::No,
    ] {
        assert!(!dialog.accepted(&other), "{other:?}");
    }
    assert!(Dialog::ready().accepted(&custom("Restart")));
    assert!(matches!(
        Dialog::not_installed().buttons(),
        MessageButtons::OkCustom(only) if only == "OK"
    ));
}

/// One line for each tenth, so a large update does not fill the log.
#[test]
fn the_progress_lines_come_at_each_tenth() {
    let mut progress = Progress::default();
    let lines: Vec<u64> = (0..1000)
        .filter_map(|_| progress.add(1, Some(1000)))
        .collect();
    assert_eq!(lines, [10, 20, 30, 40, 50, 60, 70, 80, 90, 100]);

    let mut progress = Progress::default();
    assert_eq!(progress.add(55, Some(100)), Some(50));
    assert_eq!(progress.add(4, Some(100)), None);
    // More than the server said.
    assert_eq!(progress.add(500, Some(100)), Some(100));
    assert_eq!(progress.add(500, Some(100)), None);

    for unknown in [None, Some(0)] {
        let mut progress = Progress::default();
        assert_eq!(progress.add(100, unknown), None, "{unknown:?}");
    }
}

#[test]
fn only_the_nsis_installer_is_quiet() {
    assert_eq!(quiet_argument(b"MZ\x90\0"), Some("/S"));
    assert_eq!(quiet_argument(b"\xd0\xcf\x11\xe0"), None);
}

/// The check comes 3 s after the start, and an app that is up to date or
/// cannot reach its feed says nothing.
#[tokio::test(start_paused = true)]
async fn the_startup_check_waits_and_is_quiet() {
    let offline = Fake::default();
    lock(&offline.checks).push_back(Err("startup feed\nis down".to_owned()));
    let log = debug::watch_log();
    for fake in [Fake::default(), offline] {
        let updates = updates(fake, ON_REQUEST);
        let began = Instant::now();
        updates.check_at_start().await;
        assert_eq!(began.elapsed(), CHECK_DELAY);
        assert_eq!(updates.seen(), ["check"]);
    }
    let error = r"ERROR AutoUpdater error: startup feed\u{a}is down";
    assert!(log.lines().iter().any(|line| line == error));
}

#[tokio::test(start_paused = true)]
async fn no_startup_check_without_the_setting_or_a_feed() {
    let off = UpdateSettings {
        check_on_startup: false,
        ..ON_REQUEST
    };
    let silent = updates(offering(&["1.1.0"]), off);
    silent.check_at_start().await;
    assert!(silent.seen().is_empty());
    let built = updates_in(offering(&["1.1.0"]), BY_ITSELF, Running::NotInstalled);
    built.check_at_start().await;
    assert!(built.seen().is_empty());
    // The menu still checks with the startup check off.
    silent.check_now().await;
    assert_eq!(silent.seen()[0], "check");
}

/// Without `auto_download`, an update found at startup is offered as the
/// menu's check offers it.
#[tokio::test(start_paused = true)]
async fn a_found_update_is_offered_then_downloaded_then_installed() {
    for at_start in BOTH {
        let updates = updates(offering(&["1.1.0"]), ON_REQUEST);
        if at_start {
            updates.check_at_start().await;
        } else {
            updates.check_now().await;
        }
        assert_eq!(
            updates.seen(),
            [
                "check",
                "ask Version 1.1.0 is available",
                "download 1.1.0",
                READY,
                "hand over 1.1.0"
            ]
        );
    }
}

#[tokio::test]
async fn later_downloads_nothing() {
    let fake = offering(&["1.1.0", "1.1.0"]);
    lock(&fake.answers).push_back(false);
    let updates = updates(fake, ON_REQUEST);
    updates.check_now().await;
    assert_eq!(updates.seen(), ["check", "ask Version 1.1.0 is available"]);
    updates.check_now().await;
    assert_eq!(updates.seen().len(), 5, "the next check asks again");
}

#[tokio::test]
async fn the_menus_check_always_answers() {
    let updates_off_line = Fake::default();
    lock(&updates_off_line.checks).push_back(Err("no route".to_owned()));
    for (fake, answer) in [
        (Fake::default(), "ask You are up to date"),
        (updates_off_line, "ask Could not check for updates"),
    ] {
        let updates = updates(fake, ON_REQUEST);
        updates.check_now().await;
        assert_eq!(updates.seen(), ["check", answer]);
    }
    let updates = updates_in(offering(&["1.1.0"]), ON_REQUEST, Running::NotInstalled);
    for _ in BOTH {
        updates.check_now().await;
        assert_eq!(
            updates.seen(),
            ["ask Updates work only in the installed app"]
        );
    }
}

/// With `auto_download` the startup check asks only to restart, and a
/// failed download is only logged.
#[tokio::test(start_paused = true)]
async fn auto_download_asks_only_to_restart() {
    let good = updates(offering(&["1.1.0"]), BY_ITSELF);
    good.check_at_start().await;
    assert_eq!(
        good.seen(),
        ["check", "download 1.1.0", READY, "hand over 1.1.0"]
    );

    let fake = offering(&["1.1.0"]);
    lock(&fake.downloads).push_back(Err("404 for 1.1.0".to_owned()));
    let log = debug::watch_log();
    let cut = updates(fake, BY_ITSELF);
    cut.check_at_start().await;
    assert_eq!(cut.seen(), ["check", "download 1.1.0"]);
    assert_eq!(cut.quit(), None);
    let error = "ERROR AutoUpdater error: 404 for 1.1.0";
    assert!(log.lines().iter().any(|line| line == error));
}

/// The user who asked hears of the download that starts by itself.
#[tokio::test]
async fn the_menus_check_says_that_a_download_started() {
    let updates = updates(offering(&["1.1.0"]), BY_ITSELF);
    updates.check_now().await;
    assert_eq!(
        updates.seen(),
        [
            "check",
            "download 1.1.0",
            "ask Version 1.1.0 is downloading",
            READY,
            "hand over 1.1.0"
        ]
    );
}

/// Whoever took Download wants to know that it failed, also when the
/// startup check asked.
#[tokio::test(start_paused = true)]
async fn a_download_the_user_took_tells_how_it_failed() {
    let fake = offering(&["1.1.0", "1.1.0"]);
    lock(&fake.downloads).push_back(Err("cut".to_owned()));
    let updates = updates(fake, ON_REQUEST);
    updates.check_at_start().await;
    assert_eq!(
        updates.seen(),
        [
            "check",
            "ask Version 1.1.0 is available",
            "download 1.1.0",
            "ask Could not download the update"
        ]
    );
    updates.check_now().await;
    assert_eq!(updates.seen()[3], READY, "the next try works");
}

/// A click while the startup check runs makes that check the user's,
/// and starts no second one.
#[tokio::test(start_paused = true)]
async fn a_click_during_the_startup_check_takes_it_over() {
    let fake = Fake {
        slow_check: Some(Semaphore::new(0)),
        ..Fake::default()
    };
    let updates = updates(fake, ON_REQUEST);
    let first = Arc::clone(&updates);
    let first = tokio::spawn(async move { first.check_at_start().await });
    sleep(CHECK_DELAY * 2).await;
    updates.check_now().await;
    assert_eq!(updates.seen(), ["check"]);
    updates.outside.slow_check.as_ref().unwrap().add_permits(1);
    first.await.unwrap();
    assert_eq!(updates.seen(), ["ask You are up to date"]);
}

/// A click during a download says so and starts no second one, and the
/// user then hears that it failed.
#[tokio::test(start_paused = true)]
async fn a_click_during_a_download_says_so() {
    let fake = Fake {
        slow_download: Some(Semaphore::new(0)),
        ..offering(&["1.1.0"])
    };
    lock(&fake.downloads).push_back(Err("cut".to_owned()));
    let updates = updates(fake, BY_ITSELF);
    let first = Arc::clone(&updates);
    let first = tokio::spawn(async move { first.check_at_start().await });
    sleep(CHECK_DELAY * 2).await;
    for _ in BOTH {
        updates.check_now().await;
    }
    assert_eq!(
        updates.seen(),
        [
            "check",
            "download 1.1.0",
            "ask Version 1.1.0 is downloading",
            "ask Version 1.1.0 is downloading"
        ]
    );
    let gate = updates.outside.slow_download.as_ref();
    gate.unwrap().add_permits(1);
    first.await.unwrap();
    assert_eq!(updates.seen(), ["ask Could not download the update"]);
}

/// An open dialog is the answer to a second click.
#[tokio::test]
async fn a_click_with_a_dialog_open_does_nothing() {
    for running in [Running::Installed, Running::NotInstalled] {
        let fake = Fake {
            slow_answer: Some(Semaphore::new(0)),
            ..Fake::default()
        };
        let updates = updates_in(fake, ON_REQUEST, running);
        let first = Arc::clone(&updates);
        let first = tokio::spawn(async move { first.check_now().await });
        settle().await;
        let open = updates.seen();
        assert!(open.last().unwrap().starts_with("ask "), "{open:?}");
        updates.check_now().await;
        assert!(updates.seen().is_empty());
        updates.outside.slow_answer.as_ref().unwrap().add_permits(2);
        first.await.unwrap();
        updates.check_now().await;
        assert_eq!(updates.seen(), open, "a closed dialog lets the next in");
    }
}

/// Later keeps the download, so the next check goes straight to Restart,
/// unless the feed has moved on.
#[tokio::test]
async fn a_downloaded_update_is_kept_until_a_newer_one() {
    let fake = offering(&["1.1.0", "1.1.0", "1.2.0"]);
    lock(&fake.answers).extend([true, false, false, true, false]);
    let updates = updates(fake, ON_REQUEST);
    updates.check_now().await;
    assert_eq!(updates.seen()[2..], ["download 1.1.0", READY]);
    updates.check_now().await;
    assert_eq!(updates.seen(), ["check", READY]);
    updates.check_now().await;
    assert_eq!(
        updates.seen(),
        [
            "check",
            "ask Version 1.2.0 is available",
            "download 1.2.0",
            READY
        ]
    );
}

/// A version that the feed no longer offers is not installed later.
#[tokio::test]
async fn a_version_the_feed_takes_back_is_dropped() {
    let fake = offering(&["1.1.0"]);
    lock(&fake.answers).extend([true, false]);
    let updates = updates(fake, BY_ITSELF);
    updates.check_now().await;
    updates.check_now().await;
    assert_eq!(updates.seen().last().unwrap(), "ask You are up to date");
    assert_eq!(updates.quit(), None);
}

/// A downloaded update goes in once, at the quit, only with
/// `auto_install`.
#[tokio::test(start_paused = true)]
async fn the_quit_installs_only_with_auto_install() {
    for auto_install in BOTH {
        let fake = offering(&["1.1.0"]);
        lock(&fake.answers).push_back(false);
        let settings = UpdateSettings {
            auto_install,
            ..BY_ITSELF
        };
        let updates = updates(fake, settings);
        assert_eq!(updates.quit(), None);
        updates.check_at_start().await;
        let taken = auto_install.then(|| "1.1.0".to_owned());
        assert_eq!(updates.quit(), taken);
        assert_eq!(updates.quit(), None);
    }
}

/// A package manager may have put a newer version in place meanwhile,
/// or the user may have removed the app.
#[tokio::test(start_paused = true)]
async fn the_quit_leaves_an_app_that_changed_on_disk() {
    let fake = Fake {
        replaced: true,
        ..offering(&["1.1.0"])
    };
    lock(&fake.answers).push_back(false);
    let updates = updates(fake, BY_ITSELF);
    let log = debug::watch_log();
    updates.check_at_start().await;
    assert_eq!(updates.quit(), None);
    let line = format!("INFO {REPLACED}");
    assert!(log.lines().contains(&line));
}

/// Closing the app with Update Ready open is the same quit, and a
/// Restart that comes after it does nothing.
#[tokio::test(start_paused = true)]
async fn the_quit_installs_with_the_question_still_open() {
    let fake = Fake {
        slow_answer: Some(Semaphore::new(0)),
        ..offering(&["1.1.0"])
    };
    let updates = updates(fake, BY_ITSELF);
    let first = Arc::clone(&updates);
    let first = tokio::spawn(async move { first.check_at_start().await });
    sleep(CHECK_DELAY * 2).await;
    assert_eq!(updates.seen().last().unwrap(), READY);
    assert_eq!(updates.quit().as_deref(), Some("1.1.0"));
    updates.outside.slow_answer.as_ref().unwrap().add_permits(1);
    first.await.unwrap();
    assert!(updates.seen().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_quit_that_is_not_the_users_installs_nothing() {
    let fake = offering(&["1.1.0"]);
    lock(&fake.answers).push_back(false);
    let updates = updates(fake, BY_ITSELF);
    updates.check_at_start().await;
    updates.hold();
    assert_eq!(updates.quit(), None);
}

/// A signal or a failure ends the app while the update still downloads, and
/// the download ends while the servers stop. The exit then installs
/// nothing all the same.
#[tokio::test(start_paused = true)]
async fn a_download_that_ends_during_the_stop_is_not_installed() {
    let fake = Fake {
        slow_download: Some(Semaphore::new(0)),
        ..offering(&["1.1.0"])
    };
    lock(&fake.answers).push_back(false);
    let updates = updates(fake, BY_ITSELF);
    let first = Arc::clone(&updates);
    let first = tokio::spawn(async move { first.check_at_start().await });
    sleep(CHECK_DELAY * 2).await;
    updates.hold();
    let gate = updates.outside.slow_download.as_ref();
    gate.unwrap().add_permits(1);
    first.await.unwrap();
    assert_eq!(updates.seen(), ["check", "download 1.1.0", READY]);
    assert_eq!(updates.quit(), None);
}

/// A newer download is a fresh try after an install that failed.
#[tokio::test]
async fn a_newer_version_may_install_after_one_that_failed() {
    let fake = offering(&["1.1.0", "1.2.0"]);
    lock(&fake.handovers).push_back(Handover::Failed("no room".to_owned()));
    // Downloading, Restart, Update Failed, Downloading, Later.
    lock(&fake.answers).extend([true, true, true, true, false]);
    let updates = updates(fake, BY_ITSELF);
    updates.check_now().await;
    assert_eq!(updates.quit(), None);
    updates.check_now().await;
    assert_eq!(updates.quit().as_deref(), Some("1.2.0"));
}

/// A copy in a build folder goes through every step but the install.
#[tokio::test]
async fn a_rehearsal_installs_nothing() {
    let updates = updates_in(offering(&["1.1.0"]), BY_ITSELF, Running::Rehearsal);
    updates.check_now().await;
    assert_eq!(updates.seen()[3..], [READY, FAILED]);
    assert_eq!(updates.quit(), None);
}

/// A failed install says so and starts the server again. The quit does
/// not try it once more, and the next check offers it.
#[tokio::test]
async fn a_failed_install_recovers() {
    let fake = offering(&["1.1.0", "1.1.0"]);
    lock(&fake.handovers).push_back(Handover::Failed("no room".to_owned()));
    let updates = updates(fake, BY_ITSELF);
    updates.check_now().await;
    assert_eq!(
        updates.seen()[3..],
        [READY, "hand over 1.1.0", FAILED, "recover"]
    );
    assert_eq!(updates.quit(), None);
    updates.check_now().await;
    assert_eq!(updates.seen(), ["check", READY, "hand over 1.1.0"]);
}

/// Nothing more happens once the new version takes over, while an app
/// that was quitting anyway just quits.
#[tokio::test]
async fn after_the_handover_nothing_starts() {
    let restarted = updates(offering(&["1.1.0"]), BY_ITSELF);
    restarted.check_now().await;
    restarted.seen();
    restarted.check_now().await;
    assert!(restarted.seen().is_empty());
    assert_eq!(restarted.quit(), None);

    let fake = offering(&["1.1.0"]);
    lock(&fake.handovers).push_back(Handover::Quitting);
    let quitting = updates(fake, BY_ITSELF);
    quitting.check_now().await;
    assert_eq!(quitting.seen().last().unwrap(), "hand over 1.1.0");
}

#[tokio::test]
async fn the_log_says_what_the_updates_do() {
    let log = debug::watch_log();
    let updates = updates(offering(&["7.7.7"]), ON_REQUEST);
    updates.check_now().await;
    let lines = log.lines();
    for line in [
        "INFO Checking for updates...",
        "INFO Update available: 7.7.7",
        "INFO Update downloaded",
    ] {
        assert!(lines.iter().any(|seen| seen == line), "{line}");
    }
    updates.state().step = Step::Idle;
    updates.check_now().await;
    let lines = log.lines();
    assert!(lines.iter().any(|seen| seen == "INFO No updates available"));
}

/// An exit during the install is held and remembered; one before or after
/// is not.
#[test]
fn the_gate_remembers_the_exit_it_held() {
    let gate = InstallGate::default();
    assert!(!gate.hold_exit());
    gate.close();
    assert!(!gate.open(), "no exit came meanwhile");
    gate.close();
    assert!(gate.hold_exit());
    assert!(gate.open());
    assert!(!gate.hold_exit());
    gate.close();
    assert!(!gate.open(), "an earlier one does not count again");
}

#[test]
fn a_suite_starts_again_with_its_app() {
    assert_eq!(
        start_again(Some("a".to_owned())),
        LifecycleAction::SelectApp {
            app_id: Some("a".to_owned())
        }
    );
    assert_eq!(start_again(None), LifecycleAction::Retry);
}

/// An exit waits for the install that runs, and not for ever.
#[tokio::test(start_paused = true)]
async fn the_gate_holds_an_exit_until_the_install_ends() {
    let gate = Arc::new(InstallGate::default());
    let limit = Duration::from_secs(5);
    let began = Instant::now();
    gate.wait(limit).await;
    assert!(!gate.closed() && began.elapsed().is_zero());

    gate.close();
    gate.wait(limit).await;
    assert!(gate.closed() && began.elapsed() == limit);

    let installer = Arc::clone(&gate);
    tokio::spawn(async move {
        sleep(Duration::from_secs(1)).await;
        installer.open();
    });
    gate.wait(limit).await;
    assert!(!gate.closed());
    assert_eq!(began.elapsed(), limit + Duration::from_secs(1));
}
