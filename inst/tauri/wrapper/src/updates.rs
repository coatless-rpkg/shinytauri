//! Automatic updates: when the app looks for one, what it tells the user,
//! and what becomes of one it has downloaded. It holds no Tauri type, so each
//! rule is testable without a window or a feed; `updater.rs` asks the feed,
//! shows the dialogs and installs.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rfd::{MessageButtons, MessageDialogResult};
use tokio::sync::watch;
use tokio::time::{sleep, timeout};

use crate::config::UpdateSettings;
use crate::debug::{self, Level};
use crate::logfile::escape_controls;
use crate::process::lock;
use crate::prompt::LifecycleAction;
use crate::r_launch::Os;

/// How long after the window and the tray the startup check comes.
pub const CHECK_DELAY: Duration = Duration::from_millis(3000);

/// How long an exit that cannot be held waits for an install that runs.
pub const INSTALL_WAIT: Duration = Duration::from_secs(30);

/// The shutdown screen's message while the app hands over to an update.
pub const INSTALLING: &str = "Installing the update...";

/// Why a copy in a cargo output folder installs nothing.
pub const IN_BUILD_FOLDER: &str =
    "This copy runs from a build folder, which an update would overwrite.";

/// The line for an update that a quit leaves to the next start.
const REPLACED: &str =
    "Did not install the update: the app on disk has changed since this copy started";

/// The title of every dialog that answers a check.
const CHECK_TITLE: &str = "Check for Updates";

/// Where this copy of the app runs from, which says what it may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Running {
    /// An installed app, which checks and installs.
    Installed,
    /// A cargo output folder with a local feed: it checks and downloads, but
    /// installs nothing.
    Rehearsal,
    /// A cargo output folder with no feed, a binary outside its package, or
    /// a Mac app still on its disk image: it does nothing.
    NotInstalled,
}

impl Running {
    /// The copy whose binary is in a cargo output folder or not, with a
    /// local `feed` or not, and in a package an update can replace or not.
    pub fn of(from_cargo_output: bool, feed: bool, packaged: bool) -> Running {
        match (from_cargo_output, feed, packaged) {
            (true, true, _) => Running::Rehearsal,
            (false, _, true) => Running::Installed,
            _ => Running::NotInstalled,
        }
    }

    /// Whether this copy asks a feed for updates.
    pub fn may_check(self) -> bool {
        self != Running::NotInstalled
    }

    /// Whether this copy may install one. An update replaces the folder
    /// the app is in on macOS and its file on Linux, which in a cargo output
    /// folder are the build's own.
    pub fn may_install(self) -> bool {
        self == Running::Installed
    }
}

/// How serious a dialog is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Info,
    Warning,
    Error,
}

/// One dialog, in shinyelectron's words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialog {
    pub kind: Kind,
    pub title: &'static str,
    pub message: String,
    /// The smaller text under the message; empty for none.
    pub detail: String,
    /// The button that goes ahead, or the only one.
    pub accept: &'static str,
    /// The button that does not, which closing the dialog means too.
    pub decline: Option<&'static str>,
}

impl Dialog {
    /// A dialog that answers a check, with OK.
    fn answer(kind: Kind, message: impl Into<String>, detail: impl Into<String>) -> Dialog {
        Dialog {
            kind,
            title: CHECK_TITLE,
            message: message.into(),
            detail: detail.into(),
            accept: "OK",
            decline: None,
        }
    }

    /// The check failed with `error`.
    pub fn check_failed(error: &str) -> Dialog {
        Dialog::answer(Kind::Warning, "Could not check for updates", error)
    }

    /// This copy asks no feed.
    pub fn not_installed() -> Dialog {
        Dialog::answer(
            Kind::Info,
            "Updates work only in the installed app",
            "This copy was not installed from a release, so it cannot check for updates.",
        )
    }

    /// Nothing is newer than the running version `current`.
    pub fn up_to_date(current: &str) -> Dialog {
        Dialog::answer(
            Kind::Info,
            "You are up to date",
            format!("Version {current} is the latest version."),
        )
    }

    /// `version` downloads by itself.
    pub fn downloading(version: &str) -> Dialog {
        Dialog::answer(
            Kind::Info,
            format!("Version {version} is downloading"),
            "You will be asked to restart when it is ready.",
        )
    }

    /// `version` is there, and the running one is `current`.
    pub fn available(version: &str, current: &str) -> Dialog {
        Dialog {
            accept: "Download",
            decline: Some("Later"),
            ..Dialog::answer(
                Kind::Info,
                format!("Version {version} is available"),
                format!("You have version {current}."),
            )
        }
    }

    /// The download failed with `error`.
    pub fn download_failed(error: &str) -> Dialog {
        Dialog::answer(Kind::Warning, "Could not download the update", error)
    }

    /// The update is downloaded.
    pub fn ready() -> Dialog {
        Dialog {
            kind: Kind::Info,
            title: "Update Ready",
            message: "A new version has been downloaded. Restart now to apply the update?"
                .to_owned(),
            detail: String::new(),
            accept: "Restart",
            decline: Some("Later"),
        }
    }

    /// The install failed with `error`.
    pub fn install_failed(error: &str) -> Dialog {
        Dialog {
            kind: Kind::Error,
            title: "Update Failed",
            message: "The update could not be installed.".to_owned(),
            detail: format!("{error}\n\nPlease restart the app manually."),
            accept: "OK",
            decline: None,
        }
    }

    /// rfd's title and description. Windows shows the title as the caption
    /// alone. macOS and Linux show it as the dialog's bold text, which is the
    /// message's place, so a dialog with a detail keeps its title to itself
    /// there.
    pub fn texts(&self, os: Os) -> (String, String) {
        let (title, message) = (self.title.to_owned(), self.message.clone());
        if self.detail.is_empty() {
            return (title, message);
        }
        match os {
            Os::Windows => (title, format!("{message}\n\n{}", self.detail)),
            Os::Mac | Os::Linux => (message, self.detail.clone()),
        }
    }

    /// rfd's buttons. The first is the default on every system, and the
    /// second is what Escape and the close button give.
    pub fn buttons(&self) -> MessageButtons {
        let accept = self.accept.to_owned();
        match self.decline {
            Some(decline) => MessageButtons::OkCancelCustom(accept, decline.to_owned()),
            None => MessageButtons::OkCustom(accept),
        }
    }

    /// Whether `result` is the button that goes ahead: macOS and Windows
    /// name it, and Linux gives its slot.
    pub fn accepted(&self, result: &MessageDialogResult) -> bool {
        match result {
            MessageDialogResult::Custom(label) => label == self.accept,
            MessageDialogResult::Ok => true,
            _ => false,
        }
    }
}

/// How far a download has come, for its log lines.
#[derive(Debug, Default)]
pub struct Progress {
    received: u64,
    /// The tenths the last line gave.
    tenths: u64,
}

impl Progress {
    /// Counts `len` more bytes of `total`, and gives the percentage when the
    /// download has passed another tenth. A size the server does not give
    /// makes no line.
    pub fn add(&mut self, len: usize, total: Option<u64>) -> Option<u64> {
        self.received += len as u64;
        let total = total.filter(|total| *total > 0)?;
        let tenths = (self.received.min(total) * 10) / total;
        if tenths == self.tenths {
            return None;
        }
        self.tenths = tenths;
        Some(tenths * 10)
    }
}

/// The argument that keeps the Windows installer in `installer` from showing
/// anything. Only the NSIS one takes it. An msi installs for the whole
/// machine, so it has to ask for an administrator, which its quiet mode never
/// does: it shows its progress bar instead.
pub fn quiet_argument(installer: &[u8]) -> Option<&'static str> {
    installer.starts_with(b"MZ").then_some("/S")
}

/// A downloaded update, whose signature has been checked.
pub struct Ready<U> {
    pub update: U,
    pub bytes: Vec<u8>,
}

/// How Restart ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handover {
    /// The update is installed and the app starts again.
    Restarting,
    /// The app was already quitting, so nothing was installed.
    Quitting,
    /// The install failed with this text, and the app stays.
    Failed(String),
}

/// What the checks need from outside: the feed, the user and the installer.
pub trait Outside: Send + Sync + 'static {
    /// An update the feed offers.
    type Update: Send + Sync + 'static;

    fn version(update: &Self::Update) -> &str;

    /// Asks the feed for a version newer than the running one.
    fn check(&self) -> impl Future<Output = Result<Option<Self::Update>, String>> + Send;

    /// Downloads `update` and checks its signature.
    fn download(
        &self,
        update: &Self::Update,
    ) -> impl Future<Output = Result<Vec<u8>, String>> + Send;

    /// Shows `dialog` and waits for its answer: whether it was accepted.
    fn ask(&self, dialog: Dialog) -> impl Future<Output = bool> + Send;

    /// Stops the app's servers, installs `ready` and starts the app again.
    fn hand_over(&self, ready: Arc<Ready<Self::Update>>) -> impl Future<Output = Handover> + Send;

    /// Starts what [`Outside::hand_over`] stopped, after it failed.
    fn recover(&self);

    /// Whether the app on disk is no longer the one that runs.
    fn replaced(&self) -> bool;
}

/// What the updates are doing. One thing at a time: a check, its dialogs, the
/// download and the install follow each other.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Idle,
    Checking,
    /// The version that downloads.
    Downloading(String),
    /// A dialog is open.
    Asking,
    Installing,
}

/// What a check that is asked for does.
#[derive(Debug, PartialEq, Eq)]
enum Begin {
    Check,
    /// This copy asks no feed.
    SayNotInstalled,
    /// This version downloads already.
    SayDownloading(String),
    /// Something else runs, which tells the user itself.
    Nothing,
}

struct State<U> {
    step: Step,
    /// Whether the user asked for the check, and so hears how it ends.
    asked: bool,
    ready: Option<Arc<Ready<U>>>,
    /// Whether `ready` could not be installed.
    failed: bool,
    /// Whether the app ends without installing. Nothing takes it back.
    held: bool,
}

/// The run's updates.
pub struct Updates<O: Outside> {
    outside: O,
    settings: UpdateSettings,
    running: Running,
    /// The running version.
    version: String,
    state: Mutex<State<O::Update>>,
}

impl<O: Outside> Updates<O> {
    pub fn new(
        outside: O,
        settings: UpdateSettings,
        running: Running,
        version: String,
    ) -> Updates<O> {
        Updates {
            outside,
            settings,
            running,
            version,
            state: Mutex::new(State {
                step: Step::Idle,
                asked: false,
                ready: None,
                failed: false,
                held: false,
            }),
        }
    }

    /// The check after the app has started, [`CHECK_DELAY`] from now. It
    /// tells the user only of an update.
    pub async fn check_at_start(&self) {
        if !self.settings.check_on_startup || !self.running.may_check() {
            return;
        }
        sleep(CHECK_DELAY).await;
        if self.begin(false) == Begin::Check {
            self.check().await;
        }
    }

    /// Help > Check for Updates..., which answers every outcome with a
    /// dialog. While the startup check or a download runs, that one answers.
    pub async fn check_now(&self) {
        match self.begin(true) {
            Begin::Check => self.check().await,
            Begin::SayNotInstalled => {
                self.outside.ask(Dialog::not_installed()).await;
                self.to(Step::Idle);
            }
            Begin::SayDownloading(version) => {
                self.outside.ask(Dialog::downloading(&version)).await;
            }
            Begin::Nothing => {}
        }
    }

    /// With `auto_install`, the downloaded update for an app that quits, whose
    /// servers have stopped: once, and not one that failed to install, nor
    /// after [`Updates::hold`], nor over an app that is no longer the running
    /// one.
    pub fn take_for_quit(&self) -> Option<Arc<Ready<O::Update>>> {
        if !self.settings.auto_install || !self.running.may_install() {
            return None;
        }
        let mut state = self.state();
        if state.held || state.failed || state.step == Step::Installing {
            return None;
        }
        let ready = state.ready.take()?;
        if self.outside.replaced() {
            debug::log(Level::Info, REPLACED);
            return None;
        }
        Some(ready)
    }

    /// Keeps the exit that follows from installing, also an update whose
    /// download ends only now.
    pub fn hold(&self) {
        self.state().held = true;
    }

    /// What a check does now, which the user `asked` for or the startup did.
    fn begin(&self, asked: bool) -> Begin {
        let mut state = self.state();
        let (step, begin) = match &state.step {
            Step::Idle if self.running.may_check() => (Step::Checking, Begin::Check),
            Step::Idle => (Step::Asking, Begin::SayNotInstalled),
            Step::Downloading(version) if asked => {
                let version = version.clone();
                (
                    Step::Downloading(version.clone()),
                    Begin::SayDownloading(version),
                )
            }
            busy => (busy.clone(), Begin::Nothing),
        };
        state.asked = asked || (state.asked && begin != Begin::Check);
        state.step = step;
        begin
    }

    async fn check(&self) {
        debug::log(Level::Info, "Checking for updates...");
        match self.outside.check().await {
            Err(error) => {
                log_error(&error);
                self.tell(Dialog::check_failed(&error)).await;
            }
            Ok(None) => {
                debug::log(Level::Info, "No updates available");
                // The feed may have taken a downloaded version back.
                self.state().ready = None;
                self.tell(Dialog::up_to_date(&self.version)).await;
            }
            Ok(Some(update)) => self.found(update).await,
        }
    }

    /// Downloads `update`, at once with `auto_download` and else once the
    /// user wants it, then asks to restart.
    async fn found(&self, update: O::Update) {
        let version = O::version(&update).to_owned();
        debug::log(Level::Info, &format!("Update available: {version}"));
        if self.has_ready(&version) {
            self.to(Step::Asking);
            return self.offer_restart().await;
        }
        let downloaded = if self.settings.auto_download {
            let asked = {
                let mut state = self.state();
                state.step = Step::Downloading(version.clone());
                state.asked
            };
            let notice = async {
                if asked {
                    self.outside.ask(Dialog::downloading(&version)).await;
                }
            };
            tokio::join!(self.download(update), notice).0
        } else {
            self.to(Step::Asking);
            let dialog = Dialog::available(&version, &self.version);
            if !self.outside.ask(dialog).await {
                return self.to(Step::Idle);
            }
            {
                let mut state = self.state();
                state.step = Step::Downloading(version);
                state.asked = true;
            }
            self.download(update).await
        };
        match downloaded {
            Ok(()) => self.offer_restart().await,
            Err(error) => self.tell(Dialog::download_failed(&error)).await,
        }
    }

    /// Downloads `update` and keeps it.
    async fn download(&self, update: O::Update) -> Result<(), String> {
        let bytes = self
            .outside
            .download(&update)
            .await
            .inspect_err(|error| log_error(error))?;
        debug::log(Level::Info, "Update downloaded");
        let mut state = self.state();
        state.ready = Some(Arc::new(Ready { update, bytes }));
        state.failed = false;
        state.step = Step::Asking;
        Ok(())
    }

    /// Asks to restart into the downloaded update. Restart hands over to it.
    /// When it cannot be installed, the app says so and starts its server
    /// again.
    async fn offer_restart(&self) {
        if !self.outside.ask(Dialog::ready()).await {
            return self.to(Step::Idle);
        }
        // The app may have quit, and taken it, with the dialog open.
        let Some(ready) = self.state().ready.clone() else {
            return self.to(Step::Idle);
        };
        if !self.running.may_install() {
            log_error(IN_BUILD_FOLDER);
            self.outside
                .ask(Dialog::install_failed(IN_BUILD_FOLDER))
                .await;
            return self.to(Step::Idle);
        }
        self.to(Step::Installing);
        match self.outside.hand_over(ready).await {
            Handover::Restarting => {}
            Handover::Quitting => self.to(Step::Idle),
            Handover::Failed(error) => {
                log_error(&error);
                {
                    let mut state = self.state();
                    state.step = Step::Asking;
                    state.failed = true;
                }
                self.outside.ask(Dialog::install_failed(&error)).await;
                self.outside.recover();
                self.to(Step::Idle);
            }
        }
    }

    /// Ends the check with `dialog`, when the user asked for it.
    async fn tell(&self, dialog: Dialog) {
        let asked = {
            let mut state = self.state();
            if state.asked {
                state.step = Step::Asking;
            }
            state.asked
        };
        if asked {
            self.outside.ask(dialog).await;
        }
        self.to(Step::Idle);
    }

    /// Whether `version` has been downloaded.
    fn has_ready(&self, version: &str) -> bool {
        let state = self.state();
        let ready = state.ready.as_ref();
        ready.is_some_and(|ready| O::version(&ready.update) == version)
    }

    fn to(&self, step: Step) {
        self.state().step = step;
    }

    fn state(&self) -> MutexGuard<'_, State<O::Update>> {
        lock(&self.state)
    }
}

/// Logs `error` as upstream's updater does, on one line.
pub fn log_error(error: &str) {
    let error = escape_controls(error);
    debug::log(Level::Error, &format!("AutoUpdater error: {error}"));
}

/// What starts a suite again after a failed install: the app that was open,
/// or with none the launcher, which is what Retry shows then.
pub fn start_again(open_app: Option<String>) -> LifecycleAction {
    match open_app {
        Some(app_id) => LifecycleAction::SelectApp {
            app_id: Some(app_id),
        },
        None => LifecycleAction::Retry,
    }
}

/// Whether the app hands over to an update, from the stop of its servers to
/// the end of the install. An exit then waits: cutting the install short
/// could leave half an app.
pub struct InstallGate {
    closed: watch::Sender<bool>,
    /// Whether an exit was held.
    exit_held: AtomicBool,
}

impl Default for InstallGate {
    fn default() -> InstallGate {
        InstallGate {
            closed: watch::Sender::new(false),
            exit_held: AtomicBool::new(false),
        }
    }
}

impl InstallGate {
    /// The handover begins.
    pub fn close(&self) {
        self.exit_held.store(false, SeqCst);
        self.closed.send_replace(true);
    }

    /// The install has ended. Gives whether an exit was held meanwhile, which
    /// is then due.
    pub fn open(&self) -> bool {
        self.closed.send_replace(false);
        self.exit_held.swap(false, SeqCst)
    }

    /// Whether the app hands over.
    pub fn closed(&self) -> bool {
        *self.closed.borrow()
    }

    /// Whether an exit asked for now is held, and remembers it when it is.
    pub fn hold_exit(&self) -> bool {
        let held = self.closed();
        if held {
            self.exit_held.store(true, SeqCst);
        }
        held
    }

    /// Waits until the install has ended, or for `limit`.
    pub async fn wait(&self, limit: Duration) {
        let mut closed = self.closed.subscribe();
        let _ = timeout(limit, closed.wait_for(|closed| !closed)).await;
    }
}

#[cfg(test)]
mod tests {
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
}
