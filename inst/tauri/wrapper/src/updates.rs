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
#[path = "unit_tests/updates.rs"]
mod tests;
