//! The container backend: the app runs in a Docker or Podman container that
//! the engine's command line starts, on the start generation in
//! [`super::generation`]. A start checks the settings, finds the engine's
//! program and its host, checks that the engine answers, removes the
//! containers left behind (under the single-instance lock, those of this run's
//! instance; then this app's that have ended), makes the image ready and the
//! copy of the app that the container mounts, then runs the container with
//! `--rm`, follows its log from its start, reads its host port and waits until
//! it answers, in order, while `wait` watches for the container's end, before
//! ready and after. A container that a start gives up is removed once per
//! container through [`Removals`]. A stop removes the container it takes, or
//! waits for the removals in progress, within one deadline, and the panic hook
//! removes the recorded container ([`remove_recorded_container`]).

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout, timeout_at};

use super::generation::{Attempt, Current, Shared};
use super::native::succeeded;
use super::{StartError, UsageTarget};
use crate::config::{DEFAULT_STARTUP_TIMEOUT_MS, ShellConfig};
use crate::container::{
    BUILDX_LIMIT, CONTEXT_INSPECT_LIMIT, EngineKind, IMAGE_INSPECT_LIMIT, INSPECT_LIMIT,
    LEFTOVER_LIMIT, LOCK_RETRY, LOG_END_WAIT, LOGS_TAIL_LIMIT, LatestLine, MACHINE_INSPECT_LIMIT,
    NEITHER_FOUND, PIPE_INFO_LIMIT, PODMAN_INFO_LIMIT, PORT_LIMIT, PROBE_LIMIT, PS_LIMIT,
    PULL_LIMIT, READY_INTERVAL, REMOVE_LIMIT, RUN_LIMIT, RestartBudget, RunPlan, STATUS_WINDOW,
    STOP_MARGIN, VERSION_LIMIT, VolumeRules, WAIT_RESTART_DELAY, WAIT_RESTART_WINDOW,
    WAIT_RESTARTS, app_fingerprint, app_message, build_args, build_message, buildx_version_args,
    check_engine, container_name, context_inspect_args, could_not_remove_line, current_platform,
    dockerfile_label, engine_line, env_args, host_line, image_current_line, image_inspect_args,
    image_name, image_needs_build_line, info_args, inspect_status_args, instance_args,
    label_from_inspect, label_inspect_args, leftover_args, leftover_removed_line, logs_follow_args,
    logs_tail_args, machine_inspect_args, not_removed_line, parse_container_id, parse_host_port,
    parse_ids, parse_wait_code, pipe_info_args, port_args, pull_args, rm_args, rm_removed,
    run_args, running_args, running_line, says_not_found, server_version_args, status_text,
    stop_args, version_args, volume_arg, wait_args,
};
use crate::debug::{self, Level};
use crate::download::{RENAME_RETRY_LIMIT, random_hex16, rename_waits};
use crate::engine::{
    Engine, EngineDiscovery, Host, WINDOWS_PIPES, docker_sockets, find_program, old_docker_warning,
    parse_server, socket_file,
};
use crate::instance::InstanceTag;
use crate::lines::{SCREEN_LINES, last_lines, screen_message};
use crate::logfile;
use crate::preferences::slug_or_default;
use crate::process::{
    Cancel, ChildSpec, Detached, DetachedEnd, ExitInfo, OUTPUT_WAIT, Probe, STDERR_TAIL_BYTES,
    STOP_GRACE, StderrTail, Supervised, ToolEnd, cancel_pair, finish_readers, launch_detached,
    lock, run_out, run_probe, spawn_reader, start_detached, start_group, start_reader_keeping,
};
use crate::r_launch::Os;
use crate::readiness::{Readiness, format_seconds, wait_for_server};
use crate::status::{Phase, Status, StatusLog};
use crate::usage;

/// `finding_runtime`'s message.
const DETECTING: &str = "Detecting container engine...";

/// The error when Docker runs Windows containers.
const WINDOWS_CONTAINERS: &str = "Docker is running Windows containers, and this app needs \
     Linux containers.\n\nSwitch Docker Desktop to Linux containers and try again.";

/// `app_exit`'s message after a stop that took no container.
const SHUTTING_DOWN: &str = "Shutting down...";

/// `cleanup`'s message, once a stop's `stop -t 3` has ended.
const REMOVING: &str = "Removing container...";

/// `app_exit`'s message once `rm -f` has removed the container.
const REMOVED: &str = "Container removed. Shutting down...";

/// `app_exit`'s message when `stop -t 3` or `rm -f` would not start, or
/// `rm -f` failed.
const SHUTDOWN_COMPLETE: &str = "Shutdown complete";

/// The opening status of a build of an image with no label.
const BUILDING: &str = "Building container image (first launch)...";

/// The opening status of a build of an image whose label names other files
/// (`a947dca:inst/electron/backends/container.js:478-484`).
const REBUILDING: &str = "Rebuilding container image for this version of the app...";

/// The reasons, which a start on an image that may be out of date adds to its
/// error (`a947dca:inst/electron/backends/container.js:465-466`, `:551-552`).
const LABEL_UNREADABLE: &str = "The container engine could not say which files the container \
     image was built from, so the image was used as it is. It may be out of date. The engine \
     said:";
const BUILD_FAILED: &str = "This version of the app could not build its container image, so \
     the image built before was used. It may lack packages this version needs. The build failed \
     with:";

/// How the image step ended, for `debug::mark("container_image", ...)`.
const PULLED: &str = "pulled";
const BUILT: &str = "built";
const CURRENT: &str = "current";
const LOCAL: &str = "local";

/// `starting_server`'s opening message.
const STARTING: &str = "Starting container...";

/// `server_ready`'s message, with no `port` member.
const READY: &str = "Container ready";

/// The container's row in Resource Usage.
const USAGE_LABEL: &str = "Container";

/// The error when `port` gives no host port.
const NO_HOST_PORT: &str = "Could not determine the container host port";

/// The end of the reports when the container printed no line that is
/// not blank.
const PRINTED_NOTHING: &str = "It printed nothing that could be read.";

/// What the pull error says after a pull past its limit, the 10 minutes of
/// `PULL_LIMIT`, as upstream's
/// (`a947dca:inst/electron/backends/container.js:132`).
const PULL_TOO_LONG: &str = "The pull did not finish within 10 minutes.";

/// The folder under the wrapper home that holds the wrapper's own files, as
/// `preferences.rs` names it.
const WRAPPER_DIR: &str = ".shinytauri";

/// The start of an app copy's name, before its fingerprint.
const COPY_PREFIX: &str = "app-";

/// The start of the name of a copy in progress, before its pid.
const PART_PREFIX: &str = "app.part-";

/// The copy lock's file, beside the copies.
const LOCK_FILE: &str = ".lock";

/// How the app copy was found, in its DEBUG line.
const REUSED: &str = "reused";
const REFRESHED: &str = "refreshed";

/// What the container backend reads from `shinytauri.json`.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerSettings {
    /// `docker` or `podman`; `None` tries both. Any other is refused.
    pub engine: Option<String>,
    /// The image to run; `None` runs the app's own image.
    pub image: Option<String>,
    /// The image's tag; `None` is `latest`.
    pub tag: Option<String>,
    /// Whether a configured image is pulled at each start.
    pub pull_on_start: bool,
    /// Each host side and its container side, in file order.
    pub volumes: Vec<(String, Value)>,
    /// Each environment variable and its value, in file order.
    pub env: Vec<(String, Value)>,
    /// `backend_config.app_slug`: it names the app's own image and,
    /// through `slug_or_default`, the label of its containers.
    pub slug: Option<String>,
    /// The type of the app [`Container::start`] starts, which names the
    /// app's own image when there is no slug.
    /// [`Container::start_app`] takes the type from its [`AppSource`].
    pub app_type: String,
    /// The port the app's server listens on inside the container.
    pub server_port: u16,
    /// How long the server has to answer.
    pub startup_timeout: Duration,
    /// How long a stop may take; the deadline comes from it.
    pub shutdown_timeout: Duration,
}

impl ContainerSettings {
    /// The settings in `cfg`.
    pub fn from_config(cfg: &ShellConfig) -> ContainerSettings {
        let backend = &cfg.backend_config;
        ContainerSettings {
            engine: backend.container_engine.clone(),
            image: backend.container_image.clone(),
            tag: backend.container_tag.clone(),
            pull_on_start: backend.pull_on_start,
            volumes: backend.container_volumes.0.clone(),
            env: backend.container_env.0.clone(),
            slug: backend.app_slug.clone(),
            app_type: backend.app_type.clone(),
            server_port: cfg.server_port,
            startup_timeout: Duration::from_millis(backend.startup_timeout_ms()),
            shutdown_timeout: Duration::from_millis(cfg.shutdown_timeout),
        }
    }
}

impl Default for ContainerSettings {
    /// No engine, image or tag; a pull at each start; no volumes or env; no
    /// slug; an R app on port 3838; and `shinytauri.json`'s default limits
    /// of 180 s to start and 10 s to stop.
    fn default() -> ContainerSettings {
        ContainerSettings {
            engine: None,
            image: None,
            tag: None,
            pull_on_start: true,
            volumes: Vec::new(),
            env: Vec::new(),
            slug: None,
            app_type: "r-shiny".to_owned(),
            server_port: 3838,
            startup_timeout: Duration::from_millis(DEFAULT_STARTUP_TIMEOUT_MS),
            shutdown_timeout: Duration::from_secs(10),
        }
    }
}

/// Every time limit a container start and stop runs under. Tests
/// shorten them. A text that names a limit names the one in
/// force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerLimits {
    /// `<engine> --version`, run only when no engine is set.
    pub version: Duration,
    /// `podman machine inspect`.
    pub machine_inspect: Duration,
    /// `podman info`.
    pub podman_info: Duration,
    /// `docker context inspect`.
    pub context_inspect: Duration,
    /// Each `docker -H <pipe> info` on Windows.
    pub pipe_info: Duration,
    /// Docker's reachability probe.
    pub probe: Duration,
    /// The leftover listings, and each `rm -f` of the sweep.
    pub leftover: Duration,
    /// `<engine> buildx version`.
    pub buildx: Duration,
    /// `<engine> image inspect`.
    pub image_inspect: Duration,
    /// `<engine> pull`.
    pub pull: Duration,
    /// The `ps` listing before old app copies are deleted.
    pub ps: Duration,
    /// `<engine> run`; a stop does not cancel it.
    pub run: Duration,
    /// `<engine> port`.
    pub port: Duration,
    /// `<engine> logs --tail`.
    pub logs_tail: Duration,
    /// How long a report of the container's end waits for its followed log
    /// to end.
    pub log_end: Duration,
    /// `<engine> inspect --format {{.State.Status}}`.
    pub inspect: Duration,
    /// Each `stop -t 3` and `rm -f` on a failure path, for a superseded start,
    /// or by name, and each `rm -f` of the instance sweep.
    pub remove: Duration,
    /// The stop's deadline is its start plus `shutdown_timeout` minus this.
    pub stop_margin: Duration,
    /// The copy lock's retry.
    pub lock_retry: Duration,
    /// How long after `wait` ends it starts again while the container runs.
    pub wait_restart_delay: Duration,
    /// The window `wait_restarts` counts in.
    pub wait_restart_window: Duration,
    /// At most one build or log status per this long.
    pub status_window: Duration,
    /// The readiness poll's interval.
    pub ready_interval: Duration,
    /// At most this many `wait` restarts within `wait_restart_window`.
    pub wait_restarts: usize,
}

impl Default for ContainerLimits {
    fn default() -> ContainerLimits {
        ContainerLimits {
            version: VERSION_LIMIT,
            machine_inspect: MACHINE_INSPECT_LIMIT,
            podman_info: PODMAN_INFO_LIMIT,
            context_inspect: CONTEXT_INSPECT_LIMIT,
            pipe_info: PIPE_INFO_LIMIT,
            probe: PROBE_LIMIT,
            leftover: LEFTOVER_LIMIT,
            buildx: BUILDX_LIMIT,
            image_inspect: IMAGE_INSPECT_LIMIT,
            pull: PULL_LIMIT,
            ps: PS_LIMIT,
            run: RUN_LIMIT,
            port: PORT_LIMIT,
            logs_tail: LOGS_TAIL_LIMIT,
            log_end: LOG_END_WAIT,
            inspect: INSPECT_LIMIT,
            remove: REMOVE_LIMIT,
            stop_margin: STOP_MARGIN,
            lock_retry: LOCK_RETRY,
            wait_restart_delay: WAIT_RESTART_DELAY,
            wait_restart_window: WAIT_RESTART_WINDOW,
            status_window: STATUS_WINDOW,
            ready_interval: READY_INTERVAL,
            wait_restarts: WAIT_RESTARTS,
        }
    }
}

/// What the checks before any engine command give: the engine, if set,
/// the image `run` uses, and the `-e` pairs.
type Checked = (Option<EngineKind>, String, Vec<(String, String)>);

/// What a start holds once it runs a container: the engine
/// that runs it, the container's name, and its ID once `run` has given one.
/// The start keeps a copy of its own, so that it still knows its container
/// once a stop or a newer start has taken the slot.
#[derive(Clone)]
struct Slot {
    engine: Engine,
    name: String,
    id: Option<String>,
}

impl Slot {
    /// What a removal of the container names: its ID, or its name while no
    /// ID is known. It also keys the removal.
    fn target(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.name)
    }
}

/// The process-wide record of the container the latest start runs, for the
/// panic hook.
static RECORD: Mutex<Option<Record>> = Mutex::new(None);

/// What the panic hook needs to remove a container: the engine's program
/// and environment, the container's name, and its ID once `run` has given
/// one.
struct Record {
    program: PathBuf,
    env: Vec<(OsString, Option<OsString>)>,
    name: String,
    id: Option<String>,
}

/// The name and ID in the record, for tests.
#[doc(hidden)]
pub fn recorded() -> Option<(String, Option<String>)> {
    lock(&RECORD)
        .as_ref()
        .map(|record| (record.name.clone(), record.id.clone()))
}

/// The panic hook's removal: `rm -f` of the recorded
/// container, by its ID, or by its name before `run` has given one, through
/// [`launch_detached`], which waits for nothing, since the hook may run with
/// no tokio runtime. The record is read with `try_lock`: a poisoned lock
/// still gives its value, and a record that another thread holds, which may
/// be the panicking one, is skipped, as `kill_registered_groups` does.
pub fn remove_recorded_container() {
    let spec = {
        let record = match RECORD.try_lock() {
            Ok(record) => record,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let Some(record) = record.as_ref() else {
            return;
        };
        let target = record.id.as_deref().unwrap_or(&record.name);
        ChildSpec::new(record.program.as_os_str())
            .args(rm_args(target))
            .envs(record.env.clone())
    };
    // A panic has nothing to do about a removal that would not start.
    let _ = launch_detached(&spec);
}

/// Records `slot`'s container in place of any other, before `run`.
fn record(slot: &Slot) {
    *lock(&RECORD) = Some(Record {
        program: slot.engine.program.clone(),
        env: slot.engine.env(),
        name: slot.name.clone(),
        id: slot.id.clone(),
    });
}

/// Gives the record `id` when it still names the container `name`.
fn record_id(name: &str, id: &str) {
    if let Some(record) = lock(&RECORD).as_mut().filter(|r| r.name == name) {
        record.id = Some(id.to_owned());
    }
}

/// Clears the record when it still names the container `name`.
fn forget(name: &str) {
    let mut record = lock(&RECORD);
    if record.as_ref().is_some_and(|r| r.name == name) {
        *record = None;
    }
}

/// How far one container's removal has got: `stop -t 3` runs, `rm -f` runs, or
/// it is done, with the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Stopping,
    Removing,
    Done(Removed),
}

/// The result of a removal: `Ok` is "Container removed. Shutting down...", and
/// `Failed`, when a command would not start or `rm -f` failed, is "Shutdown
/// complete".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removed {
    Ok,
    Failed,
}

impl Removed {
    /// `app_exit`'s message for this result.
    fn text(self) -> &'static str {
        match self {
            Removed::Ok => REMOVED,
            Removed::Failed => SHUTDOWN_COMPLETE,
        }
    }
}

/// One removal in progress: its container, which the last `rm -f` names,
/// and the receiver of its stages.
struct Entry {
    slot: Slot,
    stages: watch::Receiver<Stage>,
}

/// The removals in progress, one per container, keyed by [`Slot::target`]. Each path that takes a container's slot, or gives up
/// a container no slot names, enters the removal here while it holds the
/// shared lock. This lock is taken only after the shared one, and nothing
/// that holds it takes the shared one.
#[derive(Default)]
struct Removals(Mutex<HashMap<String, Entry>>);

/// What entering a removal gives: the removal to run, or, when one of the
/// same container is in progress already, its container and the receiver of
/// its stages, to follow it (a second request waits for the first).
enum Entered {
    Runs(Removal),
    Joins(Slot, watch::Receiver<Stage>),
}

impl Removals {
    /// Enters the removal of `slot`'s container and gives it, to run once
    /// the shared lock is let go; `None` when one is in progress already.
    fn enter(&self, slot: Slot) -> Option<Removal> {
        match self.enter_or_join(slot) {
            Entered::Runs(removal) => Some(removal),
            Entered::Joins(..) => None,
        }
    }

    /// Enters the removal of `slot`'s container, or joins the one in
    /// progress.
    fn enter_or_join(&self, slot: Slot) -> Entered {
        let mut entries = lock(&self.0);
        if let Some(entry) = entries.get(slot.target()) {
            return Entered::Joins(slot, entry.stages.clone());
        }
        let first = if slot.id.is_some() {
            Stage::Stopping
        } else {
            Stage::Removing
        };
        let (stages, receiver) = watch::channel(first);
        let entry = Entry {
            slot: slot.clone(),
            stages: receiver,
        };
        entries.insert(slot.target().to_owned(), entry);
        Entered::Runs(Removal { slot, stages })
    }

    /// Each removal in progress that is not done yet: its container and the
    /// receiver of its stages.
    fn in_progress(&self) -> Vec<(Slot, watch::Receiver<Stage>)> {
        lock(&self.0)
            .values()
            .filter(|entry| !matches!(*entry.stages.borrow(), Stage::Done(_)))
            .map(|entry| (entry.slot.clone(), entry.stages.clone()))
            .collect()
    }

    /// Drops the entry of `target`, whose removal has ended.
    fn leave(&self, target: &str) {
        lock(&self.0).remove(target);
    }
}

/// The result of the removal whose stages `stages` follows, once it is
/// done; `Failed` when it went without one.
async fn finished(stages: &mut watch::Receiver<Stage>) -> Removed {
    let done = stages.wait_for(|stage| matches!(stage, Stage::Done(_)));
    match done.await.map(|stage| *stage) {
        Ok(Stage::Done(removed)) => removed,
        _ => Removed::Failed,
    }
}

/// One container's removal, entered in [`Removals`]: the container, and
/// the sender of its stages.
struct Removal {
    slot: Slot,
    stages: watch::Sender<Stage>,
}

impl Removal {
    /// The removal on a failure path, for a superseded start, or by name: DEBUG `Removing container <id>`, then `stop -t 3
    /// <id>`, waited for up to `limit` and left to end by itself after
    /// that, then `rm -f <id>`, not waited for; with no ID, `rm -f <name>`
    /// alone. Both start outside the registry with null stdout and stderr.
    /// The record is cleared once `rm -f` has started, and the
    /// entry leaves `removals` at the end. It pushes no status.
    async fn run_quietly(self, removals: &Removals, limit: Duration) {
        let Removal { slot, stages } = self;
        let target = slot.target();
        debug::debug(&format!("Removing container {target}"));
        let mut removed = Removed::Ok;
        if let Some(id) = &slot.id {
            match start_detached(&slot.engine.spec(stop_args(id)), false) {
                Ok(stop) => {
                    let _ = stop.wait(Some(limit)).await;
                }
                Err(_) => removed = Removed::Failed,
            }
            stages.send_replace(Stage::Removing);
        }
        // Dropped at once: nothing waits for `rm -f`, and tokio reaps it.
        match start_detached(&slot.engine.spec(rm_args(target)), false) {
            Ok(_) => forget(&slot.name),
            Err(_) => removed = Removed::Failed,
        }
        stages.send_replace(Stage::Done(removed));
        removals.leave(target);
    }
}

/// What a stop took from the current start, in `end_for_stop`'s critical
/// section.
enum Taken {
    /// No slot, or a slot whose `run` is in flight, with no ID yet. Its name
    /// is kept for the last `rm -f`.
    NoContainer(Option<Slot>),
    /// A slot with an ID, and its container's removal, entered in
    /// [`Removals`] in the same critical section.
    Container(Entered),
}

/// The deadline has passed.
#[derive(Clone, Copy, Debug)]
struct PastDeadline;

/// One stop: the generation core, the stop's own generation,
/// under which it pushes, the log, and its deadline.
struct Stopping<'a> {
    shared: &'a Shared<Slot>,
    generation: u64,
    log: &'a StatusLog,
    deadline: Instant,
}

impl Stopping<'_> {
    /// Pushes `phase` `message` while no newer start or stop has come.
    fn tell(&self, phase: Phase, message: impl Into<String>) {
        // A newer start or stop shows its own statuses instead.
        let _ = self
            .shared
            .push(self.generation, self.log, Status::new(phase, message));
    }

    /// The time left until the deadline.
    fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// `work`'s output, unless the deadline passes first.
    async fn by<T>(&self, work: impl Future<Output = T>) -> Result<T, PastDeadline> {
        timeout_at(self.deadline, work)
            .await
            .map_err(|_| PastDeadline)
    }

    /// Waits until the deadline for the start `newest` to settle.
    async fn settled(&self, newest: u64) -> Result<(), PastDeadline> {
        let left = self.left();
        if self.shared.wait_settled(newest, left).await {
            return Ok(());
        }
        debug::debug(&format!(
            "The start did not settle within {} ms; stopping anyway",
            left.as_millis()
        ));
        Err(PastDeadline)
    }

    /// Waits until the deadline for `child`, and gives its code and stderr;
    /// a child still running at the deadline ends by itself.
    async fn ended(&self, child: Detached) -> Result<(Option<i64>, String), PastDeadline> {
        match child.wait(Some(self.left())).await {
            DetachedEnd::Exited { code, stderr } => Ok((code, stderr)),
            DetachedEnd::Running => Err(PastDeadline),
        }
    }
}

/// `stopping_server`'s message for `slot`'s container, which has an ID.
fn stopping_text(slot: &Slot) -> String {
    format!("Stopping container {}...", slot.target())
}

/// The WARN for the container `id`, which `why` kept from being removed; gives
/// `Failed`.
fn could_not_remove(id: &str, why: &str) -> Removed {
    debug::log(Level::Warn, &could_not_remove_line(id, why));
    Removed::Failed
}

/// How the watcher of the container's end saw the container go.
#[derive(Clone, Debug, PartialEq, Eq)]
enum WatchEnd {
    /// `wait` printed the container's exit code.
    Exited(i64),
    /// The container stopped, its code unknown: `wait`, or the `inspect`
    /// after a `wait` that printed no code, answered that the engine no
    /// longer knows it, as once `--rm` has removed it.
    Gone,
    /// The engine is lost: `wait` printed no code and `inspect` neither
    /// said `running` nor that the container is gone, or `wait` was started
    /// again too often. It holds `wait`'s stderr.
    Lost(String),
}

/// The watcher's result, `None` until it has one. Once the
/// watcher has gone without one, which a cancel does, the channel is
/// closed.
type Ends = watch::Receiver<Option<WatchEnd>>;

/// Why a start runs an image that may be out of date, with the
/// error that made it: the engine's answer to the label inspect, or the
/// build's error text, trimmed. A start that then fails before
/// ready says so (`a947dca:inst/electron/backends/container.js:640-647`).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ImageNote {
    /// The engine could not read the image's label, so the image there was
    /// used as it is.
    LabelUnreadable(String),
    /// The rebuild failed or would not start, so the image built before
    /// was used.
    BuildFailed(String),
}

impl ImageNote {
    /// The note's reason, the line before its error.
    fn reason(&self) -> &'static str {
        match self {
            ImageNote::LabelUnreadable(_) => LABEL_UNREADABLE,
            ImageNote::BuildFailed(_) => BUILD_FAILED,
        }
    }

    /// The error that made it.
    fn error(&self) -> &str {
        match self {
            ImageNote::LabelUnreadable(error) | ImageNote::BuildFailed(error) => error,
        }
    }

    /// What the note adds to an error's message: `\n\n<reason>\n` and the
    /// last [`SCREEN_LINES`] lines of its error that are not blank.
    fn screen(&self) -> String {
        format!(
            "\n\n{}\n{}",
            self.reason(),
            last_lines(self.error(), SCREEN_LINES)
        )
    }

    /// What the note adds to an error's `detail.stderr`: `\n\n<reason>\n`
    /// and all of its error.
    fn detail(&self) -> String {
        format!("\n\n{}\n{}", self.reason(), self.error())
    }
}

/// `message` with what `note`, if any, adds to it ([`ImageNote::screen`]).
fn noted_message(message: String, note: Option<&ImageNote>) -> String {
    match note {
        Some(note) => message + &note.screen(),
        None => message,
    }
}

/// `details`, an error's `detail.stderr`, with what `note`, if any, adds
/// to it ([`ImageNote::detail`]): after `details` without the white space
/// at its end, or alone when `details` holds nothing, as upstream trims
/// `${logs}${detailImageNote}`
/// (`a947dca:inst/electron/backends/container.js:801`, `:1004`). A failed
/// `run`'s stderr is joined the same way, where upstream leaves its line
/// end before the note (`:857`).
fn noted_details(details: &str, note: Option<&ImageNote>) -> String {
    let Some(note) = note else {
        return details.to_owned();
    };
    let details = details.trim_end();
    let added = note.detail();
    if details.is_empty() {
        added.trim_start().to_owned()
    } else {
        format!("{details}{added}")
    }
}

/// A start's container once it runs and is registered: the start's own slot,
/// which holds the ID, the ID, the result of the watcher of the container's
/// end, the follower of its log, which the report after ready takes over, and
/// the start's image note, if any. Each start has its own, so the shared
/// backend of a suite never gives one pick's log or note to another.
struct Running {
    own: Slot,
    id: String,
    ends: Ends,
    follower: Arc<LogFollower>,
    note: Option<ImageNote>,
}

/// What a start lets go of its container with, and which outlives the
/// start for the report after ready: the generation core, the removals in
/// progress and the limits in force. Clones share the first two.
#[derive(Clone)]
struct Teardown {
    shared: Arc<Shared<Slot>>,
    removals: Arc<Removals>,
    limits: ContainerLimits,
}

impl Teardown {
    /// Whose removal it is: the start `generation` lets
    /// go of its container `own` in the critical section of `current`, the
    /// shared lock it holds. A slot that still names the container is taken
    /// back. One that no longer does, for a container that `registered`,
    /// means a stop or a newer start has taken it and removes it: nothing
    /// more is done. Otherwise, as for a container that never registered
    /// and that no taker knew of, the removal is entered in `removals`,
    /// `status` is pushed while the start is current, and once the lock is
    /// let go the removal runs with no status, not waited for. Gives
    /// `Reported` when `status` was pushed, else `Superseded`.
    fn let_go(
        &self,
        mut current: MutexGuard<'_, Option<Current<Slot>>>,
        generation: u64,
        log: &StatusLog,
        own: Slot,
        registered: bool,
        status: Option<Status>,
    ) -> StartError {
        if current.as_ref().is_some_and(|c| c.held.name == own.name) {
            *current = None;
        } else if registered {
            return StartError::Superseded;
        }
        let removal = self.removals.enter(own);
        let reported = match status {
            Some(status) if self.shared.is_current(generation) => {
                log.push(status);
                true
            }
            _ => false,
        };
        drop(current);
        self.remove_quietly(removal);
        if reported {
            StartError::Reported
        } else {
            StartError::Superseded
        }
    }

    /// Runs `removal`, if any, on a task of its own ([`Removal::run_quietly`])
    /// under `limits.remove`, so the start that gave the container up never
    /// waits for it.
    fn remove_quietly(&self, removal: Option<Removal>) {
        if let Some(removal) = removal {
            let (removals, limit) = (Arc::clone(&self.removals), self.limits.remove);
            tokio::spawn(async move { removal.run_quietly(&removals, limit).await });
        }
    }

    /// The report after ready, for the start `generation` and its `running`
    /// container of `image`, raced against the start's `cancel`: once the
    /// watcher has a result, an end waits up to `limits.log_end` for the
    /// follower's end and gives `server_crashed`
    /// `The app's container stopped unexpectedly (exit code <n>).`, whatever
    /// the code, or `... unexpectedly.` for a container the engine no longer
    /// knows, with the last lines of what the follower followed from the
    /// container's start, the only log read after ready, and all of it in the
    /// details ([`crashed_after_ready`]); a lost engine gives `server_crashed`
    /// `Lost the connection to <Engine>.` with `wait`'s stderr. The follower
    /// is stopped, then [`Teardown::let_go`] takes the slot back while it
    /// still names the container, enters the removal, pushes the status while
    /// the start is current, and removes the container. A cancel, which a stop
    /// or a newer start sends, stops the follower and reports nothing: whoever
    /// took the slot removes the container.
    async fn report_after_ready(
        self,
        generation: u64,
        cancel: Cancel,
        log: Arc<StatusLog>,
        running: Running,
        image: String,
    ) {
        // A crash after ready has no image note.
        let Running {
            own,
            id,
            mut ends,
            follower,
            note: _,
        } = running;
        let kind = own.engine.kind;
        let report = async {
            let code = match watched(&mut ends).await? {
                WatchEnd::Exited(code) => Some(code),
                WatchEnd::Gone => None,
                WatchEnd::Lost(stderr) => return Some(lost_status(kind, stderr)),
            };
            follower.ended(self.limits.log_end).await;
            Some(crashed_after_ready(code, &id, &image, &follower.text()))
        };
        let status = tokio::select! {
            biased;
            () = cancel.cancelled() => None,
            status = report => status,
        };
        follower.stop().await;
        if let Some(status) = status {
            let current = self.shared.lock();
            let _ = self.let_go(current, generation, &log, own, true, Some(status));
        }
    }
}

/// The app a container start serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSource {
    /// The app's folder, which the copy the container mounts is made from.
    pub folder: PathBuf,
    /// The app's type, which names the app's own image when there is no
    /// image or slug.
    pub app_type: String,
    /// A suite app's id, which goes into its copy's fingerprint;
    /// `None` for a single app.
    pub app_id: Option<String>,
}

/// Takes the lines of a container's followed log while its start speaks for
/// it: each line, or piece of a long one,
/// that is not blank and that [`says_not_found`] does not match, as the
/// container printed it, untrimmed. These are the lines upstream's
/// `output()` passes (`f22d49e:inst/electron/backends/container.js:877-879`),
/// so an engine's own not-found error is never logged as the app's. The
/// log file takes them through [`app_line_sink`]; tests read the log
/// through a sink of their own.
///
/// A sink runs while the follower holds its pipe's pending line and its
/// quiet gate, so it must never call back into the follower, whose `text()`
/// and `stop()` take those locks: that would deadlock.
/// [`app_line_sink`] takes no argument, so it holds nothing of the
/// follower; it only formats the line and logs it.
pub type LineSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Upstream's `[app] <line>` for `piece`, a piece of a container's followed
/// log (`f22d49e:inst/electron/shared/main.js:74-76`): the piece
/// as the container printed it, less one trailing `\r`, with its control
/// characters escaped ([`logfile::escape_controls`]), so the line stays one
/// line and cannot pass for one of the wrapper's own. `None` for a blank
/// piece and one that [`says_not_found`], as upstream's `output()` leaves
/// them out (`f22d49e:inst/electron/backends/container.js:877-879`).
pub fn app_line(piece: &str) -> Option<String> {
    let piece = piece.strip_suffix('\r').unwrap_or(piece);
    if piece.trim().is_empty() || says_not_found(piece) {
        return None;
    }
    Some(format!("[app] {}", logfile::escape_controls(piece)))
}

/// The production [`LineSink`]: each piece's [`app_line`], if any,
/// at INFO, which reaches stderr and the log file under the threshold.
pub fn app_line_sink() -> LineSink {
    Arc::new(|piece: &str| {
        if let Some(line) = app_line(piece) {
            debug::log(Level::Info, &line);
        }
    })
}

/// Serves the app from a container.
pub struct Container {
    /// The folder that holds `dockerfiles/`, and `app/`, the app that
    /// [`Container::start`] starts.
    resources: PathBuf,
    /// The wrapper home, whose `.shinytauri` is refused as a mount.
    home: PathBuf,
    settings: ContainerSettings,
    /// Where the engine's program and Docker's sockets are looked for; tests point it at the fake engine.
    discovery: EngineDiscovery,
    limits: ContainerLimits,
    shared: Arc<Shared<Slot>>,
    /// The removals in progress, which outlive the start that began them.
    removals: Arc<Removals>,
    /// Takes the followed logs' lines, when set.
    sink: Option<LineSink>,
    /// The run's instance, whose key labels each container and,
    /// under the lock, picks the leftovers the first start removes.
    instance: Option<InstanceTag>,
    /// Whether this backend's instance sweep has run to its end. Held across the sweep, so a later start waits for it.
    instance_swept: tokio::sync::Mutex<bool>,
}

impl Container {
    /// A backend for the app in `<resources>/app`, or for the apps that
    /// [`Container::start_app`] is given, with `home` as the wrapper home,
    /// finding the engine through `discovery`.
    pub fn new(
        resources: PathBuf,
        home: PathBuf,
        settings: ContainerSettings,
        discovery: EngineDiscovery,
    ) -> Container {
        Container {
            resources,
            home,
            settings,
            discovery,
            limits: ContainerLimits::default(),
            shared: Arc::new(Shared::new()),
            removals: Arc::default(),
            sink: None,
            instance: None,
            instance_swept: tokio::sync::Mutex::new(false),
        }
    }

    /// The same backend under `limits`.
    pub fn with_limits(self, limits: ContainerLimits) -> Container {
        Container { limits, ..self }
    }

    /// The same backend, whose followed logs give their lines to `sink`.
    pub fn with_line_sink(self, sink: LineSink) -> Container {
        Container {
            sink: Some(sink),
            ..self
        }
    }

    /// The same backend for the run's instance `tag`: its key labels each container, and when the run holds the lock
    /// the first start removes every container left with that key.
    pub fn with_instance(self, tag: Option<InstanceTag>) -> Container {
        Container {
            instance: tag,
            ..self
        }
    }

    /// Whether a container runs: the current start holds one with an ID.
    pub fn is_running(&self) -> bool {
        self.container_id().is_some()
    }

    /// The ID of the container the current start holds, for tests.
    #[doc(hidden)]
    pub fn container_id(&self) -> Option<String> {
        self.shared
            .lock()
            .as_ref()
            .and_then(|current| current.held.id.clone())
    }

    /// What Resource Usage reads: the engine's `stats` of the
    /// container whose server is ready, by the ID the start holds.
    pub fn usage_target(&self) -> UsageTarget {
        let serving = self.shared.serving();
        match serving.and_then(|slot| slot.id.map(|id| (slot.engine, id))) {
            Some((engine, id)) => {
                let args = usage::stats_args(engine.kind == EngineKind::Podman, &id);
                UsageTarget::Container {
                    label: USAGE_LABEL,
                    spec: engine.spec(args.into_iter().map(OsString::from).collect()),
                    id,
                }
            }
            None => UsageTarget::NotServing(USAGE_LABEL),
        }
    }

    /// Starts the app in `<resources>/app`, of the settings' type, as
    /// [`Container::start_app`] does: a single app's start, whose copy's
    /// fingerprint has no id.
    pub async fn start(&self, statuses: Arc<StatusLog>) -> Result<u16, StartError> {
        let source = AppSource {
            folder: self.resources.join("app"),
            app_type: self.settings.app_type.clone(),
            app_id: None,
        };
        self.start_app(statuses, source).await
    }

    /// Starts the container of the app `source` and gives its host port, in
    /// order: `finding_runtime`; the checks but the volumes; the engine; its
    /// host; the volume checks; the probe; `runtime_found`; under the lock,
    /// the first start's sweep of this instance's containers; the leftover
    /// sweep; the image, with its note when it may be out of date, which the
    /// start keeps for its own reports before ready; the app copy, whose lock
    /// is held until `run` has ended; `starting_server` and `run`, whose
    /// container's log is followed from its registration; then the host port
    /// and readiness, raced against the watcher of the container's end, which
    /// goes on after ready with the follower
    /// ([`Teardown::report_after_ready`]). Each of these steps that fails
    /// pushes its `error` status, only while no newer start or stop has come.
    /// A start that gives up a container it ran removes it, unless a stop or a
    /// newer start has taken it.
    ///
    /// The image's name, when no image or slug is set, comes from
    /// `source`'s type, and the copy from its folder and id, so one backend
    /// serves each of a suite's container apps in turn.
    pub async fn start_app(
        &self,
        statuses: Arc<StatusLog>,
        source: AppSource,
    ) -> Result<u16, StartError> {
        let attempt = self.shared.attempt();
        let log = &*statuses;
        self.shared.push(
            attempt.generation,
            log,
            Status::new(Phase::FindingRuntime, DETECTING),
        )?;
        let (kind, image, env) = match self.check_settings(&source.app_type) {
            Ok(checked) => checked,
            Err(text) => return self.refuse(&attempt, log, text),
        };

        let mut engine = self.find_engine(&attempt, log, kind).await?;
        debug::debug(&engine_line(&engine.program));
        let host = self.find_host(&attempt, log, &engine).await?;
        debug::debug(&host_line(&host.describe()));
        engine.host = Some(host);
        let volumes = self.volume_args(&attempt, log, &engine)?;
        self.check_answers(&attempt, log, &engine).await?;
        let found = format!("Using {}", engine.kind.title());
        self.shared.push(
            attempt.generation,
            log,
            Status::new(Phase::RuntimeFound, found),
        )?;
        let slug = slug_or_default(self.settings.slug.as_deref());
        self.remove_instance_leftovers(&attempt, &engine).await?;
        self.remove_leftovers(&attempt, &engine, &slug).await?;
        let note = self.prepare_image(&attempt, log, &engine, &image).await?;
        let prepared = self
            .prepare_copy(&engine, &slug, &source, &attempt.cancel)
            .await;
        let (copy, copy_lock) = match prepared {
            Ok(prepared) => prepared,
            Err(StartError::Failed(text)) => return self.refuse(&attempt, log, text),
            Err(err) => return Err(err),
        };
        self.shared.push(
            attempt.generation,
            log,
            Status::new(Phase::StartingServer, STARTING),
        )?;
        let plan = RunPlan {
            slug,
            name: container_name(),
            server_port: self.settings.server_port,
            copy,
            volumes,
            env,
            image,
            instance: self.instance.as_ref().map(|tag| tag.key.clone()),
        };
        let ran = self.run_container(&attempt, log, engine, &plan, note).await;
        // The copy's lock goes once the container exists, or `run` failed.
        drop(copy_lock);
        let mut running = ran?;
        let teardown = self.teardown();
        match self
            .until_ready(&attempt, log, &mut running, &plan.image)
            .await
        {
            Ok(port) => {
                let (cancel, statuses) = (attempt.cancel.clone(), Arc::clone(&statuses));
                let report = teardown.report_after_ready(
                    attempt.generation,
                    cancel,
                    statuses,
                    running,
                    plan.image,
                );
                tokio::spawn(report);
                Ok(port)
            }
            Err(status) => {
                // A start that has settled hands no more lines to the sink.
                running.follower.stop().await;
                let current = self.shared.lock();
                let own = running.own;
                Err(teardown.let_go(current, attempt.generation, log, own, true, status))
            }
        }
    }

    /// What this backend's starts let go of their containers with
    /// ([`Teardown`]).
    fn teardown(&self) -> Teardown {
        Teardown {
            shared: Arc::clone(&self.shared),
            removals: Arc::clone(&self.removals),
            limits: self.limits.clone(),
        }
    }

    /// Stops the app's container within the deadline: the stop's start, plus
    /// `shutdown_timeout`, less `limits.stop_margin`. It supersedes and
    /// cancels every start and takes the current start's slot; a slot that
    /// holds an ID gets its removal entered in the same critical section.
    /// Then:
    /// - with an ID, `stopping_server` `Stopping container <id>...`, the
    ///   settle wait, and the removal ([`Container::stop_and_remove`]), or
    ///   the one of that container already in progress followed to its end
    ///   ([`Container::stop_and_follow`]): `cleanup` `Removing container...`
    ///   once `stop -t 3` has ended, and `app_exit` with the result;
    /// - with no slot, or a slot whose `run` is in flight, the settle wait,
    ///   then the wait for every removal in progress, among them the one a
    ///   start superseded during `run` enters for its container, then only
    ///   `app_exit` `Shutting down...`.
    ///
    /// Each status is pushed under the stop's own generation, so none
    /// follows a newer start's or stop's first status. When the deadline
    /// passes first, the stop ends as [`Container::past_deadline`] says,
    /// with no status after.
    pub async fn stop(&self, log: &Arc<StatusLog>) {
        let deadline = Instant::now()
            + self
                .settings
                .shutdown_timeout
                .saturating_sub(self.limits.stop_margin);
        let (taken, newest, own) =
            self.shared
                .end_for_stop(|current| match current.map(|current| current.held) {
                    Some(slot) if slot.id.is_some() => {
                        Taken::Container(self.removals.enter_or_join(slot))
                    }
                    slot => Taken::NoContainer(slot),
                });
        let stop = Stopping {
            shared: &self.shared,
            generation: own,
            log,
            deadline,
        };
        match taken {
            Taken::Container(Entered::Runs(removal)) => {
                self.stop_and_remove(&stop, removal, newest).await;
            }
            Taken::Container(Entered::Joins(slot, stages)) => {
                self.stop_and_follow(&stop, slot, stages, newest).await;
            }
            Taken::NoContainer(slot) => match self.wait_for_removals(&stop, newest).await {
                Ok(()) => stop.tell(Phase::AppExit, SHUTTING_DOWN),
                Err(PastDeadline) => self.past_deadline(slot.as_ref()),
            },
        }
    }

    /// For the slot with an ID whose removal this stop entered:
    /// `stopping_server`, the settle wait, the removal
    /// ([`Container::remove_for_stop`]), then `app_exit` with its result.
    /// The entry is done and left either way, before the deadline's last
    /// `rm -f` when the deadline passes.
    async fn stop_and_remove(&self, stop: &Stopping<'_>, removal: Removal, newest: u64) {
        let Removal { slot, stages } = removal;
        stop.tell(Phase::StoppingServer, stopping_text(&slot));
        let removed = async {
            stop.settled(newest).await?;
            self.remove_for_stop(stop, &slot, &stages).await
        }
        .await;
        stages.send_replace(Stage::Done(removed.unwrap_or(Removed::Failed)));
        self.removals.leave(slot.target());
        match removed {
            Ok(removed) => stop.tell(Phase::AppExit, removed.text()),
            Err(PastDeadline) => self.past_deadline(Some(&slot)),
        }
    }

    /// For a slot with an ID whose container's removal was in progress
    /// already: `stopping_server`, the settle wait, then that removal followed
    /// through `stages`, with `cleanup` once it has passed `Stopping` and
    /// `app_exit` with its result.
    async fn stop_and_follow(
        &self,
        stop: &Stopping<'_>,
        slot: Slot,
        mut stages: watch::Receiver<Stage>,
        newest: u64,
    ) {
        stop.tell(Phase::StoppingServer, stopping_text(&slot));
        let followed = async {
            stop.settled(newest).await?;
            // A removal that went without a result has ended its `stop` too.
            let _ = stop
                .by(stages.wait_for(|stage| *stage != Stage::Stopping))
                .await?;
            stop.tell(Phase::Cleanup, REMOVING);
            stop.by(finished(&mut stages)).await
        }
        .await;
        match followed {
            Ok(removed) => stop.tell(Phase::AppExit, removed.text()),
            Err(PastDeadline) => self.past_deadline(Some(&slot)),
        }
    }

    /// The removal of `slot`'s container for a stop, under the deadline: DEBUG
    /// `Removing container <id>`, then `stop -t 3 <id>`, waited for whatever
    /// its code, since a `stop` that fails still leads to `rm -f`; then
    /// `Removing` sent, `cleanup` `Removing container...`, and `rm -f <id>`,
    /// waited for. Both start outside the registry and keep their stderr. A
    /// command that would not start, or an `rm -f` that fails for any reason
    /// but finding the container gone ([`rm_removed`]), gives `Failed` and its
    /// WARN. The record is cleared once `rm -f` has ended.
    async fn remove_for_stop(
        &self,
        stop: &Stopping<'_>,
        slot: &Slot,
        stages: &watch::Sender<Stage>,
    ) -> Result<Removed, PastDeadline> {
        let id = slot.target();
        debug::debug(&format!("Removing container {id}"));
        let mut removed = Removed::Ok;
        match start_detached(&slot.engine.spec(stop_args(id)), true) {
            Ok(child) => {
                stop.ended(child).await?;
            }
            Err(err) => removed = could_not_remove(id, &err.to_string()),
        }
        stages.send_replace(Stage::Removing);
        stop.tell(Phase::Cleanup, REMOVING);
        match start_detached(&slot.engine.spec(rm_args(id)), true) {
            Ok(child) => {
                let (code, stderr) = stop.ended(child).await?;
                if !rm_removed(code == Some(0), &stderr) {
                    removed = could_not_remove(id, &stderr);
                }
            }
            Err(err) => removed = could_not_remove(id, &err.to_string()),
        }
        forget(&slot.name);
        Ok(removed)
    }

    /// The wait, for a stop that took no container: the settle wait, then
    /// each removal in progress until it is done. A start superseded while
    /// `run` was in flight has entered the removal of the container `run`
    /// made before it settled.
    async fn wait_for_removals(
        &self,
        stop: &Stopping<'_>,
        newest: u64,
    ) -> Result<(), PastDeadline> {
        stop.settled(newest).await?;
        let removals = self.removals.in_progress();
        stop.by(async {
            for (_, mut stages) in removals {
                finished(&mut stages).await;
            }
        })
        .await
    }

    /// Once the deadline has passed: one last `rm -f` for the stop's own
    /// container `own`, by its ID, or by its name while `run` is in flight,
    /// and for each removal still in progress, each started outside the
    /// registry with null stdout and stderr and not waited for, then WARN
    /// `Container <id> was not removed within <N>; removing it in the background`,
    /// with `<N>` from `shutdown_timeout`. The record is cleared once its
    /// `rm -f` has started.
    fn past_deadline(&self, own: Option<&Slot>) {
        let mut slots: Vec<Slot> = own.into_iter().cloned().collect();
        for (slot, _) in self.removals.in_progress() {
            if slots.iter().all(|s| s.target() != slot.target()) {
                slots.push(slot);
            }
        }
        for slot in slots {
            let target = slot.target();
            if start_detached(&slot.engine.spec(rm_args(target)), false).is_ok() {
                forget(&slot.name);
            }
            let warning = not_removed_line(target, self.settings.shutdown_timeout);
            debug::log(Level::Warn, &warning);
        }
    }

    /// The checks before any engine command, in its order: the engine, the
    /// image, named by `app_type` when no image or slug is set, and the env. A
    /// refusal gives its text.
    fn check_settings(&self, app_type: &str) -> Result<Checked, String> {
        let s = &self.settings;
        let kind = check_engine(s.engine.as_deref())?;
        let image = image_name(
            s.image.as_deref(),
            s.tag.as_deref(),
            s.slug.as_deref(),
            app_type,
        )?;
        Ok((kind, image, env_args(&s.env)?))
    }

    /// Ends the start with `error` `message`.
    fn refuse<T>(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        message: impl Into<String>,
    ) -> Result<T, StartError> {
        self.fail(attempt, log, Status::new(Phase::Error, message))
    }

    /// Ends the start with the `error` `status`, which is pushed only while
    /// no newer start or stop has come.
    fn fail<T>(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        status: Status,
    ) -> Result<T, StartError> {
        self.shared.push(attempt.generation, log, status)?;
        Err(StartError::Reported)
    }

    /// Runs the engine command `spec` under `limit` and the start's cancel. A cancelled command ends the start as superseded.
    async fn probe(
        &self,
        attempt: &Attempt<Slot>,
        spec: ChildSpec,
        limit: Duration,
    ) -> Result<Probe, StartError> {
        let probe = run_probe(&spec, Some(limit), &attempt.cancel).await;
        if probe.end == ToolEnd::Cancelled {
            Err(StartError::Superseded)
        } else {
            Ok(probe)
        }
    }

    /// The set engine's program, with no fallback to the other; with none set,
    /// the first of `docker` and `podman` whose `--version` succeeds.
    async fn find_engine(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        kind: Option<EngineKind>,
    ) -> Result<Engine, StartError> {
        if let Some(kind) = kind {
            return match self.engine_of(kind) {
                Some(engine) => Ok(engine),
                None => self.refuse(attempt, log, kind.not_found()),
            };
        }
        for kind in [EngineKind::Docker, EngineKind::Podman] {
            let Some(engine) = self.engine_of(kind) else {
                continue;
            };
            let version = engine.spec(version_args());
            if self
                .probe(attempt, version, self.limits.version)
                .await?
                .succeeded()
            {
                return Ok(engine);
            }
        }
        self.refuse(attempt, log, NEITHER_FOUND)
    }

    /// The engine `kind` at the program [`find_program`] finds, with no host
    /// yet and the PATH it was found on.
    fn engine_of(&self, kind: EngineKind) -> Option<Engine> {
        find_program(kind, &self.discovery).map(|program| Engine {
            kind,
            program,
            host: None,
            path: self.discovery.path.clone(),
        })
    }

    /// The host engine commands talk to, found as shinyelectron finds it. With
    /// none, the start ends with the engine's cannot-connect text.
    async fn find_host(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
    ) -> Result<Host, StartError> {
        let host = match engine.kind {
            EngineKind::Podman => self.podman_host(attempt, engine).await?,
            EngineKind::Docker => self.docker_host(attempt, engine).await?,
        };
        match host {
            Some(host) => Ok(host),
            None => self.refuse(attempt, log, engine.kind.cannot_connect()),
        }
    }

    /// The Podman machine's socket when it exists, else the default connection
    /// when `podman info` answers.
    async fn podman_host(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
    ) -> Result<Option<Host>, StartError> {
        let limits = &self.limits;
        let machine = engine.spec(machine_inspect_args());
        let machine = self.probe(attempt, machine, limits.machine_inspect).await?;
        let socket = machine.stdout.trim();
        if machine.succeeded() && !socket.is_empty() && Path::new(socket).exists() {
            return Ok(Some(Host::Url(format!("unix://{socket}"))));
        }
        let info = engine.spec(info_args());
        let info = self.probe(attempt, info, limits.podman_info).await?;
        Ok(info.succeeded().then_some(Host::PodmanDefault))
    }

    /// The host Docker's context names, when it names one; else, on Windows,
    /// the first pipe that answers `info`, and elsewhere the first socket of
    /// [`docker_sockets`] whose file exists.
    async fn docker_host(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
    ) -> Result<Option<Host>, StartError> {
        let limits = &self.limits;
        let context = engine.spec(context_inspect_args());
        let context = self.probe(attempt, context, limits.context_inspect).await?;
        let named = context.stdout.trim();
        if context.succeeded() && !named.is_empty() {
            return Ok(Some(Host::Url(named.to_owned())));
        }
        if self.discovery.os == Os::Windows {
            for pipe in WINDOWS_PIPES {
                let info = engine.spec(pipe_info_args(pipe));
                if self
                    .probe(attempt, info, limits.pipe_info)
                    .await?
                    .succeeded()
                {
                    return Ok(Some(Host::Url(pipe.to_owned())));
                }
            }
            return Ok(None);
        }
        Ok(docker_sockets(&self.discovery)
            .into_iter()
            .find(|url| Path::new(&socket_file(url)).exists())
            .map(Host::Url))
    }

    /// The volume checks, once the host is found, whose socket file they
    /// refuse: the `-v` text of each pair, or the start ends with the first
    /// refusal.
    fn volume_args(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
    ) -> Result<Vec<String>, StartError> {
        let socket = match &engine.host {
            Some(Host::Url(url)) if url.starts_with("unix://") => Some(socket_file(url)),
            _ => None,
        };
        let rules = VolumeRules::system(
            Os::current(),
            &self.discovery.home,
            &self.home,
            socket.as_deref(),
        );
        self.settings
            .volumes
            .iter()
            .map(|(host, container)| volume_arg(host, container, &rules))
            .collect::<Result<Vec<String>, String>>()
            .or_else(|text| self.refuse(attempt, log, text))
    }

    /// The engine answers before any image work. Docker's probe also gives the
    /// server's system and version: Windows containers end the start, and an
    /// old Docker on Linux gets a WARN line. Podman's default connection
    /// already answered the `info`, which is not run again.
    async fn check_answers(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
    ) -> Result<(), StartError> {
        let (args, limit) = match (engine.kind, &engine.host) {
            (EngineKind::Docker, _) => (server_version_args(), self.limits.probe),
            (EngineKind::Podman, Some(Host::PodmanDefault)) => return Ok(()),
            (EngineKind::Podman, _) => (info_args(), self.limits.podman_info),
        };
        let probe = self.probe(attempt, engine.spec(args), limit).await?;
        if !probe.succeeded() {
            let status = Status::new(Phase::Error, engine.kind.cannot_connect())
                .with_detail(json!({"stderr": probe.stderr}));
            return self.fail(attempt, log, status);
        }
        if engine.kind == EngineKind::Docker {
            let server = parse_server(&probe.stdout);
            debug::debug(&format!("Container engine server: {}", server.line()));
            if server.is_windows() {
                return self.refuse(attempt, log, WINDOWS_CONTAINERS);
            }
            if let Some(warning) = old_docker_warning(self.discovery.os, &server) {
                debug::log(Level::Warn, &warning);
            }
        }
        Ok(())
    }

    /// Under the single-instance lock, removes every container of this run's
    /// instance, whatever its state: no other copy of the app runs for this
    /// user and home, so each was left by a run that ended without removing
    /// it. Once per backend, before its first container runs: a start that a
    /// newer one supersedes leaves the sweep to that one, and no sweep can
    /// take a container this run started. Without the lock, or with no
    /// instance, it does nothing. Each `rm -f` runs under `limits.remove`, as
    /// the stop's does: on Podman, `rm -f` of a running container first waits
    /// out its 10 s stop timeout, which is why `stop -t 3` comes before it.
    async fn remove_instance_leftovers(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
    ) -> Result<(), StartError> {
        let Some(tag) = self.instance.as_ref().filter(|tag| tag.locked) else {
            return Ok(());
        };
        let mut swept = self.instance_swept.lock().await;
        if !*swept {
            let listing = instance_args(&tag.key);
            self.remove_listed(attempt, engine, listing, self.limits.remove)
                .await?;
            *swept = true;
        }
        Ok(())
    }

    /// Removes the containers of the app `slug` that have exited (or,
    /// on Docker, died), as the engine's own status filter picks them, each
    /// `rm -f` under `limits.leftover`. A failure is logged and the start
    /// goes on.
    async fn remove_leftovers(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
        slug: &str,
    ) -> Result<(), StartError> {
        let listing = leftover_args(engine.kind, slug);
        self.remove_listed(attempt, engine, listing, self.limits.leftover)
            .await
    }

    /// Removes with `rm -f`, each under `removal_limit`, every container
    /// that the `ps` call `listing` lists under `limits.leftover`. A failed listing or removal is logged and the start goes on.
    async fn remove_listed(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
        listing: Vec<OsString>,
        removal_limit: Duration,
    ) -> Result<(), StartError> {
        let limit = self.limits.leftover;
        let listing = self.probe(attempt, engine.spec(listing), limit).await?;
        if !listing.succeeded() {
            let reason = failure_reason(&listing, limit);
            debug::log(
                Level::Warn,
                &format!("Could not list leftover containers: {reason}"),
            );
            return Ok(());
        }
        for id in parse_ids(&listing.stdout) {
            let removal = self
                .probe(attempt, engine.spec(rm_args(&id)), removal_limit)
                .await?;
            if removal.succeeded() {
                debug::log(Level::Info, &leftover_removed_line(&id));
            } else {
                let reason = failure_reason(&removal, removal_limit);
                debug::log(
                    Level::Warn,
                    &format!("Could not remove leftover container {id}: {reason}"),
                );
            }
        }
        Ok(())
    }

    /// `<resources>/dockerfiles`, which holds the Dockerfile and is the
    /// build's context.
    fn dockerfiles(&self) -> PathBuf {
        self.resources.join("dockerfiles")
    }

    /// The image step: DEBUG `Image: <image>`, then the first of the four
    /// branches that applies, then `debug::mark("container_image", ...)` with
    /// how it ended. A failed `image inspect` reads as "the image is absent"
    /// only because the probe has passed. Only a Dockerfile that is not there
    /// (`NotFound`) means the app has none; one that cannot be read ends the
    /// start with the error. Gives the note of an image that may be out of
    /// date, which only the app's own image can have.
    async fn prepare_image(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
    ) -> Result<Option<ImageNote>, StartError> {
        debug::debug(&format!("Image: {image}"));
        let (how, note) = if self.settings.image.is_some() {
            let how = self.configured_image(attempt, log, engine, image).await?;
            (how, None)
        } else {
            match std::fs::read(self.dockerfiles().join("Dockerfile")) {
                Ok(bytes) => {
                    let label = dockerfile_label(&bytes);
                    self.current_or_built(attempt, log, engine, image, &label)
                        .await?
                }
                Err(err) if err.kind() != io::ErrorKind::NotFound => {
                    return self.fail(attempt, log, image_error(unreadable_files(&err)));
                }
                Err(_) => {
                    if !self.has_image(attempt, engine, image).await? {
                        return self.fail(attempt, log, image_error(no_dockerfile(image)));
                    }
                    debug::debug(&format!("Image {image} found locally"));
                    (LOCAL, None)
                }
            }
        };
        debug::mark("container_image", Some(how));
        Ok(note)
    }

    /// For an image the settings name. With `pull_on_start`, a pull, and after
    /// a failed pull the image already there; without it, the image already
    /// there, else a pull with no fallback.
    async fn configured_image(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
    ) -> Result<&'static str, StartError> {
        if self.settings.pull_on_start {
            let pulled = self.pull(attempt, log, engine, image).await?;
            if pulled.succeeded() {
                return Ok(PULLED);
            }
            if !self.has_image(attempt, engine, image).await? {
                return self.pull_failed(attempt, log, engine, image, &pulled);
            }
            debug::debug(&format!(
                "Pull failed but image {image} exists locally; using local copy"
            ));
            return Ok(LOCAL);
        }
        if self.has_image(attempt, engine, image).await? {
            debug::debug(&format!("Image {image} found locally"));
            return Ok(LOCAL);
        }
        let pulled = self.pull(attempt, log, engine, image).await?;
        if pulled.succeeded() {
            Ok(PULLED)
        } else {
            self.pull_failed(attempt, log, engine, image, &pulled)
        }
    }

    /// Whether `image inspect <image>` finds the image.
    async fn has_image(
        &self,
        attempt: &Attempt<Slot>,
        engine: &Engine,
        image: &str,
    ) -> Result<bool, StartError> {
        let inspect = engine.spec(image_inspect_args(image));
        let limit = self.limits.image_inspect;
        Ok(self.probe(attempt, inspect, limit).await?.succeeded())
    }

    /// The pull: `downloading_runtime` `Pulling image <image>...` with
    /// `percent: -1`, then `pull --platform <P> <image>` under `limits.pull`.
    async fn pull(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
    ) -> Result<LongRun, StartError> {
        let pulling = format!("Pulling image {image}...");
        let opening = Status::new(Phase::DownloadingRuntime, pulling).with_percent(-1);
        self.shared.push(attempt.generation, log, opening)?;
        let spec = engine.spec(pull_args(current_platform(), image));
        let limit = Some(self.limits.pull);
        self.run_long(attempt, log, &spec, Long::Pull, limit).await
    }

    /// Ends the start with the pull error ([`pull_error_text`]).
    fn pull_failed<T>(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
        pulled: &LongRun,
    ) -> Result<T, StartError> {
        let text = pull_error_text(engine.kind, image, current_platform(), pulled);
        self.fail(attempt, log, image_error(text))
    }

    /// The app's own image is used when its label is `label`, and built
    /// otherwise (`a947dca:inst/electron/backends/container.js:456-484`). A
    /// label inspect that answers that there is no such image
    /// ([`says_not_found`]) or finds no label builds. One that fails otherwise
    /// uses the image as it is when it is there, with a WARN and the note
    /// [`ImageNote::LabelUnreadable`], and builds after a WARN when it is not.
    /// The build opens with [`REBUILDING`] when the image has a label from
    /// other files, else [`BUILDING`]. Gives how the step ended and the note,
    /// if any.
    async fn current_or_built(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
        label: &str,
    ) -> Result<(&'static str, Option<ImageNote>), StartError> {
        let inspect = engine.spec(label_inspect_args(image));
        let limit = self.limits.image_inspect;
        let inspect = self.probe(attempt, inspect, limit).await?;
        let found = if inspect.succeeded() {
            label_from_inspect(&inspect.stdout)
        } else if answered_not_found(&inspect) {
            None
        } else {
            let error = what_it_said(&inspect, limit);
            let unread =
                format!("Could not read which files container image {image} was built from, so");
            // The engine's text is laid out for the file.
            let said = logfile::escape_block(&error);
            if self.has_image(attempt, engine, image).await? {
                debug::log(Level::Warn, &format!("{unread} using it as it is.\n{said}"));
                return Ok((LOCAL, Some(ImageNote::LabelUnreadable(error))));
            }
            debug::log(Level::Warn, &format!("{unread} building it.\n{said}"));
            None
        };
        if found.as_deref() == Some(label) {
            debug::debug(&image_current_line(image, label));
            return Ok((CURRENT, None));
        }
        debug::debug(&image_needs_build_line(image, found.as_deref(), label));
        let opening = if found.is_some() {
            REBUILDING
        } else {
            BUILDING
        };
        let note = self
            .build(attempt, log, engine, image, label, opening)
            .await?;
        let how = if note.is_some() { LOCAL } else { BUILT };
        Ok((how, note))
    }

    /// The build of the app's own image from `<resources>/dockerfiles`,
    /// labelled `label`: `downloading_runtime` `opening` with `percent: -1`,
    /// `buildx version`, then `buildx build`, or `build` when that failed. It
    /// has no limit. A build that fails or would not start ends the start with
    /// the error, unless the image built before is there: then that image is
    /// used, with a WARN and the note [`ImageNote::BuildFailed`], which this
    /// gives (`a947dca:inst/electron/backends/container.js:542-556`). A
    /// cancelled build ends the start as superseded.
    async fn build(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: &Engine,
        image: &str,
        label: &str,
        opening: &str,
    ) -> Result<Option<ImageNote>, StartError> {
        let opening = Status::new(Phase::DownloadingRuntime, opening).with_percent(-1);
        self.shared.push(attempt.generation, log, opening)?;
        let buildx = engine.spec(buildx_version_args());
        let buildx = self
            .probe(attempt, buildx, self.limits.buildx)
            .await?
            .succeeded();
        let context = self.dockerfiles();
        let args = build_args(buildx, current_platform(), label, image, &context);
        let built = self
            .run_long(attempt, log, &engine.spec(args), Long::Build, None)
            .await?;
        if built.succeeded() {
            debug::debug(&format!("Built image: {image}"));
            return Ok(None);
        }
        let text = build_error_text(engine.kind, image, &built);
        if !self.has_image(attempt, engine, image).await? {
            return self.fail(attempt, log, image_error(text));
        }
        // The build's text is laid out for the file.
        debug::log(
            Level::Warn,
            &format!(
                "Could not build container image {image} again, so using the image built \
                 before.\n{}",
                logfile::escape_block(&text)
            ),
        );
        Ok(Some(ImageNote::BuildFailed(text)))
    }

    /// Runs the build or the pull, `spec`, under `limit` (`None`: none) and
    /// the start's cancel. Every line of either pipe is kept
    /// in the output's last 1 MiB, in the order read, and each trimmed,
    /// non-empty one goes to DEBUG as `[container <build or pull>] <line>`.
    /// A build line's [`build_message`] waits in the throttle's slot, which each tick of
    /// `limits.status_window` sends as a `downloading_runtime` status while
    /// the start is current; once the build has ended and its pipes are read,
    /// the line still waiting is sent. A cancel stops the
    /// command's group and ends the start as superseded, with no status; the
    /// limit stops the group too.
    async fn run_long(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        spec: &ChildSpec,
        long: Long,
        limit: Option<Duration>,
    ) -> Result<LongRun, StartError> {
        if attempt.cancel.is_cancelled() {
            return Err(StartError::Superseded);
        }
        let (child, pipes) = match start_group(spec) {
            Ok(started) => started,
            Err(err) => {
                return Ok(LongRun {
                    end: ToolEnd::NotStarted(err.to_string()),
                    output: String::new(),
                });
            }
        };
        let output = Arc::new(Mutex::new(LongOutput {
            latest: LatestLine::default(),
            tail: StderrTail::new(STDERR_TAIL_BYTES),
        }));
        let stdout = spawn_reader(pipes.stdout, read_long(&output, long));
        let stderr = spawn_reader(pipes.stderr, read_long(&output, long));

        let mut ticks = interval(self.limits.status_window);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut exited = pin!(child.exited());
        let mut cancelled = pin!(attempt.cancel.cancelled());
        let mut ran_out = pin!(run_out(limit));
        let end = loop {
            tokio::select! {
                biased;
                exit = &mut exited => break ToolEnd::Exited(exit),
                () = &mut cancelled => break ToolEnd::Cancelled,
                () = &mut ran_out => break ToolEnd::TimedOut,
                _ = ticks.tick() => {
                    // A superseded start shows nothing; its cancel ends the
                    // loop.
                    let _ = self.send_latest(attempt, log, &output);
                }
            }
        };
        if !matches!(end, ToolEnd::Exited(_)) {
            child.stop(STOP_GRACE).await;
        }
        if end == ToolEnd::Cancelled {
            stdout.abort();
            stderr.abort();
            return Err(StartError::Superseded);
        }
        // The last lines can still be in the pipes when the end is seen.
        finish_readers(stdout, stderr).await;
        self.send_latest(attempt, log, &output)?;
        let output = lock(&output).tail.text();
        Ok(LongRun { end, output })
    }

    /// Sends the build message waiting in `output`'s slot, if any, as a
    /// `downloading_runtime` status of its first 100 characters, unless the
    /// start is superseded.
    fn send_latest(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        output: &Mutex<LongOutput>,
    ) -> Result<(), StartError> {
        let Some(line) = lock(output).latest.take() else {
            return Ok(());
        };
        let status = Status::new(Phase::DownloadingRuntime, status_text(&line));
        self.shared.push(attempt.generation, log, status)
    }

    /// The copy of `source`'s folder, as given and never canonicalized, that
    /// the container mounts:
    /// `<home>/.shinytauri/containers/<slug>/app-<the first 16 hex of
    /// app_fingerprint>`, whose fingerprint takes `source`'s id.
    /// Under the lock on `.lock` beside it, taken with
    /// `try_lock` every `limits.lock_retry` and given up at `cancel`:
    /// 1. a copy that is there and holds anything is used (DEBUG `App copy:
    ///    <folder> (reused)`). An empty one is deleted and made again in
    ///    step 2: a copy of an app is never empty, and an engine makes an
    ///    empty folder when a `-v` source is missing;
    /// 2. otherwise the app is copied into `app.part-<pid>-<16 hex>` and
    ///    renamed (DEBUG `App copy: <folder> (refreshed)`);
    /// 3. every `app.part-*` is deleted, and every other `app-*` too when
    ///    `ps` (under `limits.ps` and `cancel`) succeeds and lists no
    ///    created, running or paused container of the app, each renamed to
    ///    a new `app.part-*` first.
    ///
    /// A lock that fails with an error other than `WouldBlock` (a file
    /// system without locks) gets a WARN line, and the steps run unlocked.
    /// A folder that cannot be deleted is left with a WARN line; an old
    /// copy deleted partway is left as an `app.part-*`, never under its
    /// `app-*` name.
    ///
    /// Gives the copy and the lock, which the start holds until `run` has
    /// ended ([`Container::start_app`]): until the container exists, another
    /// instance's step 3, whose `ps` lists created containers, would see
    /// none and delete the copy before it is mounted.
    ///
    /// A failure gives `Failed` with `Could not copy the app to <folder>:
    /// <error>`, naming the copies' folder when even the fingerprint fails.
    /// A cancel gives `Superseded`, and a copy it stops leaves its
    /// `app.part-*` for the next start's step 3.
    async fn prepare_copy(
        &self,
        engine: &Engine,
        slug: &str,
        source: &AppSource,
        cancel: &Cancel,
    ) -> Result<(PathBuf, CopyLock), StartError> {
        let copies = self.home.join(WRAPPER_DIR).join("containers").join(slug);
        let fingerprint = {
            let (folder, app_id) = (source.folder.clone(), source.app_id.clone());
            in_blocking(move || app_fingerprint(&folder, app_id.as_deref())).await
        };
        let fingerprint = fingerprint.map_err(|err| copy_failed(&copies, &err))?;
        let name = format!("{COPY_PREFIX}{fingerprint}");
        let copy = copies.join(&name);
        let lock_path = copies.join(LOCK_FILE);
        let lock = std::fs::create_dir_all(&copies)
            .and_then(|()| {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&lock_path)
            })
            .map_err(|err| copy_failed(&copy, &err))?;
        let lock = self.take_lock(lock, &lock_path, cancel).await?;

        let how = if holds_anything(&copy) {
            REUSED
        } else {
            if let Err(err) = tokio::fs::remove_dir(&copy).await {
                leave(&copy, &err);
            }
            refresh(&source.folder, &copies, &copy, cancel).await?
        };
        self.remove_old_copies(engine, &copies, &name, slug, cancel)
            .await?;
        debug::debug(&format!("App copy: {} ({how})", copy.display()));
        Ok((copy, lock))
    }

    /// The lock: `try_lock` on `file`, at `path`, again after each
    /// `limits.lock_retry` while another holds it, until `cancel`, which
    /// gives `Superseded`, as it does before the first try. Any other error
    /// gives the WARN line, and the file comes back unlocked.
    async fn take_lock(
        &self,
        file: File,
        path: &Path,
        cancel: &Cancel,
    ) -> Result<CopyLock, StartError> {
        loop {
            if cancel.is_cancelled() {
                return Err(StartError::Superseded);
            }
            match file.try_lock() {
                Ok(()) => return Ok(CopyLock(file)),
                Err(TryLockError::WouldBlock) => {
                    tokio::select! {
                        () = tokio::time::sleep(self.limits.lock_retry) => {}
                        () = cancel.cancelled() => return Err(StartError::Superseded),
                    }
                }
                Err(TryLockError::Error(err)) => {
                    debug::log(
                        Level::Warn,
                        &format!(
                            "Could not lock {} ({err}); copying the app without the lock",
                            path.display()
                        ),
                    );
                    return Ok(CopyLock(file));
                }
            }
        }
    }

    /// In `copies`, every `app.part-*` is deleted, and every `app-*` but
    /// `keep` is renamed and deleted too ([`retire`]) when `ps` succeeds and
    /// lists no created, running or paused container of the app `slug`, which
    /// might have one mounted. The listing runs only when there is an old
    /// copy.
    async fn remove_old_copies(
        &self,
        engine: &Engine,
        copies: &Path,
        keep: &str,
        slug: &str,
        cancel: &Cancel,
    ) -> Result<(), StartError> {
        let Ok(entries) = std::fs::read_dir(copies) else {
            return Ok(());
        };
        let mut olds = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let bytes = name.as_encoded_bytes();
            if bytes.starts_with(PART_PREFIX.as_bytes()) {
                delete_or_leave(&entry.path()).await;
            } else if bytes.starts_with(COPY_PREFIX.as_bytes()) && name != keep {
                olds.push(entry.path());
            }
        }
        if olds.is_empty() {
            return Ok(());
        }
        let listing = engine.spec(running_args(slug));
        let listing = run_probe(&listing, Some(self.limits.ps), cancel).await;
        if listing.end == ToolEnd::Cancelled {
            return Err(StartError::Superseded);
        }
        if listing.succeeded() && parse_ids(&listing.stdout).is_empty() {
            for old in olds {
                retire(&old, copies).await;
            }
        }
        Ok(())
    }

    /// The `run` of `plan` and the ID: the slot set first
    /// ([`Container::hold`]), DEBUG `Running: <engine> <arguments>`, then
    /// `run` under `limits.run` with no cancel, since a stop does not cancel
    /// it. A `run` that gives no ID ends the start, which removes the
    /// container by its name; one that ended non-zero has the start's image
    /// `note` in its error. With the ID: DEBUG `Container started: <id>`, the
    /// record given the ID, the registration ([`Container::register`]), the
    /// follower of the container's log started at once, before anything else,
    /// so that a container that stops at once still leaves what it printed:
    /// with `--rm` its log goes with it ([`LogFollower`]); then the watcher of
    /// the container's end started on the container
    /// ([`Container::start_watcher`]) and `debug::mark("container_started")`.
    /// Gives the [`Running`] container, which keeps `note`.
    async fn run_container(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        engine: Engine,
        plan: &RunPlan,
        note: Option<ImageNote>,
    ) -> Result<Running, StartError> {
        let mut own = Slot {
            engine,
            name: plan.name.clone(),
            id: None,
        };
        self.hold(attempt, &own)?;
        let args = run_args(plan, Os::current());
        debug::debug(&running_line(own.engine.kind.name(), &args));
        let limit = self.limits.run;
        let run = run_probe(&own.engine.spec(args), Some(limit), &Cancel::never()).await;
        let Some(id) = run
            .succeeded()
            .then(|| parse_container_id(&run.stdout))
            .flatten()
        else {
            let status = run_error(own.engine.kind, &plan.image, &run, limit, note.as_ref());
            let current = self.shared.lock();
            let generation = attempt.generation;
            let teardown = self.teardown();
            return Err(teardown.let_go(current, generation, log, own, false, Some(status)));
        };
        debug::debug(&format!("Container started: {id}"));
        record_id(&own.name, &id);
        own.id = Some(id.clone());
        self.register(attempt, log, &own)?;
        let follower =
            LogFollower::start(&own.engine, &id, self.sink.clone(), attempt.cancel.clone());
        let ends = self.start_watcher(&own.engine, &id, &attempt.cancel);
        debug::mark("container_started", None);
        Ok(Running {
            own,
            id,
            ends,
            follower,
            note,
        })
    }

    /// Makes `own`, with no ID yet, the slot of the start just before `run`, and records it, under the shared lock
    /// and only while the start is current. A slot it replaces that holds
    /// an ID belongs to a superseded or ended start: that container's
    /// removal is entered under the same lock and runs with no status. One with no ID belongs to a start whose `run` is in
    /// flight, which removes its own container.
    fn hold(&self, attempt: &Attempt<Slot>, own: &Slot) -> Result<(), StartError> {
        let removal = {
            let mut current = self.shared.lock();
            self.shared.check(attempt.generation)?;
            record(own);
            current
                .replace(Current::new(attempt.generation, own.clone()))
                .filter(|old| old.held.id.is_some())
                .and_then(|old| self.removals.enter(old.held))
        };
        self.teardown().remove_quietly(removal);
        Ok(())
    }

    /// The registration, under the shared lock: the current start's slot
    /// gets `own`'s ID. A start superseded while `run` was in flight never
    /// registers. Whoever superseded it took or replaced a slot with no ID
    /// and removes nothing, so in the same critical section the start lets
    /// go of its container ([`Teardown::let_go`]), which removes it, and
    /// settles as superseded with no status.
    fn register(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        own: &Slot,
    ) -> Result<(), StartError> {
        let mut current = self.shared.lock();
        let held = current
            .as_mut()
            .filter(|_| self.shared.is_current(attempt.generation))
            .filter(|c| c.held.name == own.name);
        if let Some(held) = held {
            held.held.id.clone_from(&own.id);
            return Ok(());
        }
        let teardown = self.teardown();
        Err(teardown.let_go(current, attempt.generation, log, own.clone(), false, None))
    }

    /// Starts the watcher of the container's end ([`watch_container`]) on the
    /// registered container `id`, on a task of its own that ends with the
    /// watch or at `cancel`, and gives the receiver of its result.
    fn start_watcher(&self, engine: &Engine, id: &str, cancel: &Cancel) -> Ends {
        let (sender, ends) = watch::channel(None);
        let (engine, id) = (engine.clone(), id.to_owned());
        let (limits, cancel) = (self.limits.clone(), cancel.clone());
        tokio::spawn(async move {
            if let Some(end) = watch_container(&engine, &id, &limits, &cancel).await {
                sender.send_replace(Some(end));
            }
        });
        ends
    }

    /// For the `running` container: `port` under `limits.port`, raced against
    /// the cancel and the watcher of the container's end, whose result `ends`
    /// gives ([`Container::port_or_end`]), DEBUG
    /// `Container <id> mapped <server_port> -> host <host port>`, then
    /// readiness, raced against the same ([`Container::ready_or_not`]), while
    /// the follower's stdout lines become statuses. No host port gives the
    /// `error`, unless `port` says the container is gone or the watcher has
    /// already seen it stop, which gives that end's report
    /// ([`end_without_port`]). Whatever ends readiness, the follower's waiting
    /// line is sent before the next status; the follower goes on. Ready: DEBUG
    /// `Container server ready on http://127.0.0.1:<host port>`,
    /// `server_ready` `Container ready`, and the host port. A watcher's result
    /// that comes first gives its report ([`Container::early_end_status`]),
    /// and so does one there at the timeout, read once more before the timeout
    /// is reported, as upstream's `ended()` check
    /// (`a947dca:inst/electron/backends/container.js:981-984`). Otherwise the
    /// `error` the start reports, or `None` once the start is superseded.
    async fn until_ready(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        running: &mut Running,
        image: &str,
    ) -> Result<u16, Option<Status>> {
        let (engine, id) = (&running.own.engine, &running.id);
        let server_port = self.settings.server_port;
        let port = self.port_or_end(engine, id, &attempt.cancel, &mut running.ends);
        let port = match port.await {
            Ok(port) => port,
            Err(None) => return Err(None),
            Err(Some(end)) => {
                return Err(self.early_end_status(attempt, end, running, image).await);
            }
        };
        let Some(host_port) = port
            .succeeded()
            .then(|| parse_host_port(&port.stdout))
            .flatten()
        else {
            let seen = running.ends.borrow().clone();
            let Some(end) = end_without_port(&port, seen) else {
                return Err(Some(Status::new(Phase::Error, NO_HOST_PORT)));
            };
            return Err(self.early_end_status(attempt, end, running, image).await);
        };
        debug::debug(&format!(
            "Container {} mapped {server_port} -> host {host_port}",
            running.id
        ));

        let follower = &running.follower;
        let readiness = self
            .ready_or_not(attempt, log, host_port, follower, &mut running.ends)
            .await;
        // A superseded start sends nothing; the next push finds it too.
        let _ = self.send_log_line(attempt, log, follower.take_latest());
        match readiness {
            Ok(Readiness::Ready) => {
                debug::debug(&format!(
                    "Container server ready on http://127.0.0.1:{host_port}"
                ));
                let ready = Status::new(Phase::ServerReady, READY);
                match self.shared.push_ready(attempt.generation, log, ready) {
                    Ok(()) => Ok(host_port),
                    Err(_) => Err(None),
                }
            }
            Ok(Readiness::Cancelled) => Err(None),
            Ok(Readiness::TimedOut) => {
                // The watcher's result once more: `ready_or_not`'s race
                // gives the timeout when both are ready in one poll.
                let seen = running.ends.borrow().clone();
                let status = match seen {
                    Some(end) => self.early_end_status(attempt, end, running, image).await,
                    None => self.timeout_status(attempt, running, image).await,
                };
                Err(status)
            }
            Err(end) => Err(self.early_end_status(attempt, end, running, image).await),
        }
    }

    /// The `port` for the container `id` under `limits.port`, raced against
    /// `cancel` and the watcher of the container's end, whose result `ends`
    /// gives, so that a container that stops while the engine has not named
    /// its host port is reported at once: `Ok` with `port`'s answer; `Err`
    /// with the watcher's result when it comes first, or `None` once the
    /// cancel has come. Either of these stops `port` through a cancel of its
    /// own and waits for its end, so no `port` outlives the race.
    async fn port_or_end(
        &self,
        engine: &Engine,
        id: &str,
        cancel: &Cancel,
        ends: &mut Ends,
    ) -> Result<Probe, Option<WatchEnd>> {
        let spec = engine.spec(port_args(id, self.settings.server_port));
        let (stop, stopped) = cancel_pair();
        let mut port = pin!(run_probe(&spec, Some(self.limits.port), &stopped));
        let end = tokio::select! {
            biased;
            () = cancel.cancelled() => None,
            end = ended(ends) => Some(end),
            port = &mut port => return Ok(port),
        };
        stop.cancel();
        port.await;
        Err(end)
    }

    /// The readiness: `wait_for_server` on `host_port` under `startup_timeout`
    /// at `limits.ready_interval`, raced against the start's cancel and the
    /// watcher of the container's end, whose result ends the race as `Err`,
    /// while each tick of `limits.status_window` sends the stdout line waiting
    /// in `follower`.
    async fn ready_or_not(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        host_port: u16,
        follower: &LogFollower,
        ends: &mut Ends,
    ) -> Result<Readiness, WatchEnd> {
        let cancel = &attempt.cancel;
        let ready = wait_for_server(
            host_port,
            self.settings.startup_timeout,
            self.limits.ready_interval,
            || cancel.is_cancelled(),
        );
        let mut ready = pin!(ready);
        let mut cancelled = pin!(cancel.cancelled());
        let mut ended = pin!(ended(ends));
        let mut ticks = interval(self.limits.status_window);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                readiness = &mut ready => return Ok(readiness),
                () = &mut cancelled => return Ok(Readiness::Cancelled),
                end = &mut ended => return Err(end),
                _ = ticks.tick() => {
                    // A superseded start shows nothing; its cancel ends the
                    // loop.
                    let _ = self.send_log_line(attempt, log, follower.take_latest());
                }
            }
        }
    }

    /// Sends `line`, the message of a `logs -f` stdout line, as a `starting_server` status
    /// of its first 100 characters, unless the start is superseded.
    fn send_log_line(
        &self,
        attempt: &Attempt<Slot>,
        log: &StatusLog,
        line: Option<String>,
    ) -> Result<(), StartError> {
        let Some(line) = line else {
            return Ok(());
        };
        let status = Status::new(Phase::StartingServer, status_text(&line));
        self.shared.push(attempt.generation, log, status)
    }

    /// The timeout `error` for the `running` container of `image`, with its
    /// log in `detail.stderr`: `logs --tail 5000` (under `limits.logs_tail`
    /// and the cancel), stdout before stderr, since the container may still
    /// run and the engine keeps its whole log, or what its follower followed
    /// when that is empty, as when `logs --tail` fails once `--rm` has removed
    /// the container or while it removes it ([`tail_logs`],
    /// `a947dca:inst/electron/backends/container.js:989`); with the start's
    /// image note, if any. The log is dumped first ([`dump_logs`]). `None`
    /// once the start is superseded.
    async fn timeout_status(
        &self,
        attempt: &Attempt<Slot>,
        running: &Running,
        image: &str,
    ) -> Option<Status> {
        let Running {
            own, id, follower, ..
        } = running;
        let logs = tail_logs(&own.engine, id, self.limits.logs_tail, &attempt.cancel).await?;
        let logs = if logs.trim().is_empty() {
            follower.text()
        } else {
            logs
        };
        dump_logs(&logs);
        let message = format!(
            "Container server failed to start within {}.\n\nContainer ID: {id}\nImage: \
             {image}\n\nPossible causes:\n- Container image does not contain required \
             dependencies\n- App has errors that prevent it from starting\n- Port {} \
             conflict inside the container",
            format_seconds(millis(self.settings.startup_timeout)),
            self.settings.server_port
        );
        let note = running.note.as_ref();
        let details = noted_details(&logs, note);
        let status = Status::new(Phase::Error, noted_message(message, note));
        Some(status.with_detail(json!({"stderr": details})))
    }

    /// The report before ready for the `running` container of `image` that the
    /// watcher saw go: an end waits up to `limits.log_end` for its follower's
    /// end, and gives `error`
    /// `The container stopped before the Shiny server was ready (exit code <n>).`,
    /// whatever the code, or `... ready.` for a container the engine no longer
    /// knows, with the last lines of its log and all of it in the details, and
    /// the start's image note, if any ([`ended_before_ready`]). The log is
    /// what the follower followed from the container's start, or, when that is
    /// empty, `logs --tail 5000` under `limits.logs_tail` and the cancel,
    /// which is empty too when it fails ([`tail_logs`],
    /// `a947dca:inst/electron/backends/container.js:792`), and is dumped first
    /// ([`dump_logs`]). A lost engine gives `error`
    /// `Lost the connection to <Engine> while the container was starting.`
    /// with `wait`'s stderr. `None` once the start is superseded.
    async fn early_end_status(
        &self,
        attempt: &Attempt<Slot>,
        end: WatchEnd,
        running: &Running,
        image: &str,
    ) -> Option<Status> {
        let Running {
            own,
            id,
            follower,
            note,
            ..
        } = running;
        let code = match end {
            WatchEnd::Exited(code) => Some(code),
            WatchEnd::Gone => None,
            WatchEnd::Lost(stderr) => return Some(lost_while_starting(own.engine.kind, stderr)),
        };
        tokio::select! {
            biased;
            () = attempt.cancel.cancelled() => return None,
            _ = follower.ended(self.limits.log_end) => {}
        }
        let followed = follower.text();
        let logs = if followed.trim().is_empty() {
            tail_logs(&own.engine, id, self.limits.logs_tail, &attempt.cancel).await?
        } else {
            followed
        };
        dump_logs(&logs);
        Some(ended_before_ready(code, id, image, &logs, note.as_ref()))
    }
}

/// The watcher on the registered container `id`: `wait <id>` under
/// `start_group`, with no limit, until it ends or `cancel` comes. An integer
/// on its last non-empty line is the container's end. Without one, a `wait`
/// that answers that the engine no longer knows the container, as Docker's
/// does once `--rm` has removed it, means it has stopped with no code
/// ([`WatchEnd::Gone`]); otherwise `inspect --format {{.State.Status}} <id>`
/// under `limits.inspect` and `cancel`: the same answer is `Gone`; `running`
/// starts `wait` again after `limits.wait_restart_delay` while a
/// [`RestartBudget`] of `limits.wait_restarts` within
/// `limits.wait_restart_window` allows; any other answer, an `inspect` that
/// fails otherwise, or a spent budget means the engine is lost, with that
/// `wait`'s stderr. `None` once `cancel` has come: a stop or a newer start
/// owns the container then.
async fn watch_container(
    engine: &Engine,
    id: &str,
    limits: &ContainerLimits,
    cancel: &Cancel,
) -> Option<WatchEnd> {
    let mut budget = RestartBudget::new(limits.wait_restarts, limits.wait_restart_window);
    loop {
        let wait = run_probe(&engine.spec(wait_args(id)), None, cancel).await;
        if wait.end == ToolEnd::Cancelled {
            return None;
        }
        if let Some(code) = parse_wait_code(&wait.stdout) {
            return Some(WatchEnd::Exited(code));
        }
        if answered_not_found(&wait) {
            return Some(WatchEnd::Gone);
        }
        let inspect = engine.spec(inspect_status_args(id));
        let inspect = run_probe(&inspect, Some(limits.inspect), cancel).await;
        if inspect.end == ToolEnd::Cancelled {
            return None;
        }
        if answered_not_found(&inspect) {
            return Some(WatchEnd::Gone);
        }
        let running = inspect.succeeded() && last_line(&inspect.stdout) == Some("running");
        if !running || !budget.allow(std::time::Instant::now()) {
            return Some(WatchEnd::Lost(wait.stderr));
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return None,
            () = tokio::time::sleep(limits.wait_restart_delay) => {}
        }
    }
}

/// The watcher's result once it has one, or `None` once the watcher has
/// gone without one.
async fn watched(ends: &mut Ends) -> Option<WatchEnd> {
    ends.wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|end| end.clone())
}

/// The watcher's result once it has one; never, once the watcher has gone
/// without one, so that a race goes on without it.
async fn ended(ends: &mut Ends) -> WatchEnd {
    match watched(ends).await {
        Some(end) => end,
        None => std::future::pending().await,
    }
}

/// Whether an engine command failed because the engine no longer knows the
/// container, as once `--rm` has removed it.
fn answered_not_found(probe: &Probe) -> bool {
    !probe.succeeded() && says_not_found(&probe.stderr)
}

/// The end to report for a `port` that gave no host port, given the watcher's
/// result so far, `seen`: a `port` that answers that the container does not
/// exist means it has stopped, with the watcher's code if it has one, else
/// [`WatchEnd::Gone`]; after any other failure, the end the watcher has seen
/// if it saw the container stop, else `None`, which is the host port error.
fn end_without_port(port: &Probe, seen: Option<WatchEnd>) -> Option<WatchEnd> {
    if answered_not_found(port) {
        return Some(match seen {
            Some(end @ WatchEnd::Exited(_)) => end,
            _ => WatchEnd::Gone,
        });
    }
    seen.filter(|end| matches!(end, WatchEnd::Exited(_) | WatchEnd::Gone))
}

/// `logs --tail 5000 <id>` under `limit` and `cancel`: when it
/// succeeds, the container's stdout, then its stderr, as one text of their
/// last 1 MiB; empty when it does not, as upstream's `engineLog`
/// (`a947dca:inst/electron/backends/container.js:743-748`), so that the
/// engine's error is never read as the container's log: a not-found answer
/// once `--rm` has removed the container, Docker's daemon refusing the
/// logs of a container whose removal runs, or `limit` passing;
/// `None` once `cancel` has come.
async fn tail_logs(engine: &Engine, id: &str, limit: Duration, cancel: &Cancel) -> Option<String> {
    let tail = run_probe(&engine.spec(logs_tail_args(id)), Some(limit), cancel).await;
    match tail.end {
        ToolEnd::Cancelled => None,
        _ if tail.succeeded() => Some(joined(&tail.stdout, &tail.stderr)),
        _ => Some(String::new()),
    }
}

/// The dump of the log a report before ready read, as upstream's
/// `console.error` (`f22d49e:inst/electron/backends/container.js:793`,
/// `:990`): ERROR `Container logs:` then `logs` without the blank space at its
/// ends, laid out by [`logfile::escape_block`]. A log that holds only blank
/// space writes nothing (`if (logs)`). The report's status follows the dump.
fn dump_logs(logs: &str) {
    let logs = logs.trim();
    if !logs.is_empty() {
        let dump = format!("Container logs:\n{}", logfile::escape_block(logs));
        debug::log(Level::Error, &dump);
    }
}

/// The `error` before ready for the container `id` of `image` that ended with
/// `code`, `None` when the engine no longer knows it: the message names the
/// container and shows the last lines of `logs` ([`end_report`]), and the
/// details hold all of `logs`, each with what the start's image `note`, if
/// any, adds (`a947dca:inst/electron/backends/container.js:786-804`).
fn ended_before_ready(
    code: Option<i64>,
    id: &str,
    image: &str,
    logs: &str,
    note: Option<&ImageNote>,
) -> Status {
    let message = format!(
        "The container stopped before the Shiny server was ready{}",
        end_report(code, id, image, logs)
    );
    let details = noted_details(logs, note);
    Status::new(Phase::Error, noted_message(message, note)).with_detail(json!({"stderr": details}))
}

/// The `server_crashed` after ready for the container `id` of `image` that
/// ended with `code`, `None` when unknown, whatever the code: the message as
/// [`ended_before_ready`]'s, with R's and Python's detail keys
/// (`a947dca:inst/electron/backends/container.js:809-833`, which reports no
/// code 0).
fn crashed_after_ready(code: Option<i64>, id: &str, image: &str, logs: &str) -> Status {
    let message = format!(
        "The app's container stopped unexpectedly{}",
        end_report(code, id, image, logs)
    );
    Status::new(Phase::ServerCrashed, message)
        .with_detail(json!({"stderr": logs, "code": code, "signal": null}))
}

/// The rest of the messages after their first words: ` (exit code <n>).`, or
/// `.` when `code` is unknown, then
/// `\n\nContainer ID: <id>\nImage: <image>\n\n` and the last [`SCREEN_LINES`]
/// lines of `logs` that are not blank, or [`PRINTED_NOTHING`], as upstream's
/// `lastLinesOf` (`a947dca:inst/electron/backends/container.js:750-753`).
fn end_report(code: Option<i64>, id: &str, image: &str, logs: &str) -> String {
    let end = code.map_or_else(|| ".".to_owned(), |code| format!(" (exit code {code})."));
    let tail = last_lines(logs, SCREEN_LINES);
    let last = if tail.is_empty() {
        PRINTED_NOTHING.to_owned()
    } else {
        format!("Last lines of its log:\n{tail}")
    };
    format!("{end}\n\nContainer ID: {id}\nImage: {image}\n\n{last}")
}

/// The `server_crashed` after ready for a lost engine, with `wait`'s
/// stderr in the details.
fn lost_status(kind: EngineKind, stderr: String) -> Status {
    let message = format!("Lost the connection to {}.", kind.title());
    Status::new(Phase::ServerCrashed, message)
        .with_detail(json!({"stderr": stderr, "code": null, "signal": null}))
}

/// The `error` before ready for a lost engine, with `wait`'s stderr in
/// the details.
fn lost_while_starting(kind: EngineKind, stderr: String) -> Status {
    let message = format!(
        "Lost the connection to {} while the container was starting.",
        kind.title()
    );
    Status::new(Phase::Error, message).with_detail(json!({"stderr": stderr}))
}

/// The last non-empty line of `text`, trimmed, so that a warning line
/// before it, CRLF ends and blank last lines are passed over.
fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|line| !line.is_empty())
}

/// What a container's `logs -f` has given so far.
struct Followed {
    /// Each line, and each piece of a long one as a line of its own (a tail
    /// fed by both pipes, which could otherwise join one pipe's piece to the
    /// other's line), of both pipes in arrival order, but those that
    /// [`says_not_found`]: the last [`STDERR_TAIL_BYTES`], as upstream's
    /// `printedLog()` reads them
    /// (`a947dca:inst/electron/backends/container.js:741`).
    tail: StderrTail,
    /// The newest stdout line's [`app_message`], for the next
    /// `starting_server` status.
    latest: LatestLine,
}

/// `logs -f <id>` under `start_group`, from the container's registration
/// for as long as it lives, or until [`LogFollower::stop`]. Each
/// line, or piece of a long one, of either pipe goes to DEBUG as
/// `[container] <line>`, trimmed, unless it is blank; into the tail unless
/// it [`says_not_found`]; and, as the container printed it, to the sink
/// when it is neither, until the start's cancel or a stop. A stdout line's
/// [`app_message`], if it has one, waits in `latest` for the next
/// `starting_server` status, which the start sends only until it settles.
struct LogFollower {
    /// `logs -f`, or `None` when it would not start: then nothing is
    /// followed, and the follow has ended at once.
    child: Option<Supervised>,
    followed: Arc<Mutex<Followed>>,
    /// Each pipe's line whose end has not come yet: stdout's, then
    /// stderr's ([`start_reader_keeping`]).
    pending: [Arc<Mutex<String>>; 2],
    /// Set by a stop: no line reaches the sink after it.
    quiet: Arc<Mutex<bool>>,
    /// The two readers, which a stop ends once `logs -f` has had
    /// [`OUTPUT_WAIT`] to give the rest of its pipes.
    readers: [AbortHandle; 2],
    /// `true` once both readers have reached the end of their pipes.
    done: watch::Receiver<bool>,
}

impl LogFollower {
    /// Starts `logs -f <id>` and its two readers, which also hand each line
    /// to `sink`, if set, until `cancel`, the start's, comes. One
    /// that would not start follows nothing: readiness does not need it.
    fn start(
        engine: &Engine,
        id: &str,
        sink: Option<LineSink>,
        cancel: Cancel,
    ) -> Arc<LogFollower> {
        let (child, stdout, stderr) = match start_group(&engine.spec(logs_follow_args(id))) {
            Ok((child, pipes)) => (Some(child), pipes.stdout, pipes.stderr),
            Err(_) => (None, None, None),
        };
        let followed = Arc::new(Mutex::new(Followed {
            tail: StderrTail::new(STDERR_TAIL_BYTES),
            latest: LatestLine::default(),
        }));
        let pending: [Arc<Mutex<String>>; 2] = Default::default();
        let quiet = Arc::new(Mutex::new(false));
        let take = |stdout: bool| {
            follow_line(
                Arc::clone(&followed),
                sink.clone(),
                Arc::clone(&quiet),
                cancel.clone(),
                stdout,
            )
        };
        let out = start_reader_keeping(stdout, Arc::clone(&pending[0]), take(true));
        let err = start_reader_keeping(stderr, Arc::clone(&pending[1]), take(false));
        let readers = [out.abort_handle(), err.abort_handle()];
        let (ended, done) = watch::channel(false);
        tokio::spawn(async move {
            // A reader that a stop aborted has ended too.
            let _ = out.await;
            let _ = err.await;
            ended.send_replace(true);
        });
        Arc::new(LogFollower {
            child,
            followed,
            pending,
            quiet,
            readers,
            done,
        })
    }

    /// The stdout line waiting for the next status, if any, leaving none.
    fn take_latest(&self) -> Option<String> {
        lock(&self.followed).latest.take()
    }

    /// Waits up to `limit` for `logs -f` to reach the end of both pipes,
    /// which comes once the container has stopped, and says whether it did.
    /// Its pipes' end counts, not its process's, which can end before its
    /// last lines are read, as upstream waits for `close`
    /// (`a947dca:inst/electron/backends/container.js:724-738`).
    async fn ended(&self, limit: Duration) -> bool {
        let mut done = self.done.clone();
        let ended = timeout(limit, done.wait_for(|done| *done)).await;
        ended.is_ok_and(|seen| seen.is_ok())
    }

    /// What was followed: the 1 MiB tail of both pipes in arrival
    /// order, without the lines that [`says_not_found`], then each pipe's
    /// line whose end has not come yet as a last line, as upstream's
    /// `printed` holds a last line without an end
    /// (`a947dca:inst/electron/backends/container.js:882`).
    fn text(&self) -> String {
        // The readers lock their pipe's pending line before the tail, so a
        // line is never in both, or in neither.
        let pending = self.pending.each_ref().map(|pending| lock(pending));
        let mut text = lock(&self.followed).tail.text();
        for line in pending.iter().map(|line| line.as_str()) {
            if !line.is_empty() && !says_not_found(line) {
                text.push_str(line);
                text.push('\n');
            }
        }
        text
    }

    /// Stops handing lines to the sink, then ends `logs -f` and gives its
    /// readers up to [`OUTPUT_WAIT`] to read the rest before they are ended.
    /// So the rest that comes at the pipes' end never reaches the sink after
    /// a stop, as upstream's `output()` says nothing once the start no
    /// longer speaks for the container
    /// (`a947dca:inst/electron/backends/container.js:877-879`); a follow
    /// that ends by itself hands that rest to the sink once (`:909-913`).
    async fn stop(&self) {
        *lock(&self.quiet) = true;
        if let Some(child) = &self.child {
            child.stop(STOP_GRACE).await;
        }
        if !self.ended(OUTPUT_WAIT).await {
            for reader in &self.readers {
                reader.abort();
            }
        }
    }
}

/// What the follower does with each line, or piece of a long one, of one
/// pipe, its stdout when `stdout`: DEBUG
/// ([`log_line`]) when it is not blank; `latest` for a stdout line; the
/// tail unless it [`says_not_found`]; and the sink, as the container
/// printed it, when it is neither blank nor not-found, until `quiet` is set
/// or `cancel`, the start's, comes, as upstream's `output()` passes a line
/// only while its start is current
/// (`f22d49e:inst/electron/backends/container.js:877-879`). The
/// cancel comes before a stop's or a newer start's first status, so no
/// line follows it.
fn follow_line(
    followed: Arc<Mutex<Followed>>,
    sink: Option<LineSink>,
    quiet: Arc<Mutex<bool>>,
    cancel: Cancel,
    stdout: bool,
) -> impl FnMut(&str, bool) + Send + 'static {
    move |text: &str, _ended: bool| {
        let printed = !says_not_found(text);
        let line = log_line(text);
        {
            let mut followed = lock(&followed);
            if printed {
                followed.tail.push_line(text);
            }
            if stdout && let Some(message) = line.and_then(app_message) {
                followed.latest.push(message);
            }
        }
        if let Some(sink) = &sink
            && line.is_some()
            && printed
        {
            // Held while the sink runs, so a stop that sets it waits for
            // the line in hand, and none follows.
            let quiet = lock(&quiet);
            if !*quiet && !cancel.is_cancelled() {
                sink(text);
            }
        }
    }
}

/// Logs a container's log line at DEBUG as `[container] <line>`, trimmed,
/// and gives it; an empty line is skipped.
fn log_line(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    debug::debug(&format!("[container] {line}"));
    Some(line)
}

/// The `error` for a `run` that gave no ID: the text of [`run_failure_text`]
/// for one that would not start or passed `limit`; for a non-zero end,
/// [`run_failed_text`] with its stderr in `detail.stderr`, each with what
/// `note` adds; and for code 0,
/// `Could not read the container ID from <engine> run.` with its stdout, then
/// its stderr, there.
fn run_error(
    kind: EngineKind,
    image: &str,
    run: &Probe,
    limit: Duration,
    note: Option<&ImageNote>,
) -> Status {
    if let Some(text) = run_failure_text(kind, &run.end, limit) {
        return Status::new(Phase::Error, text);
    }
    if run.succeeded() {
        let message = format!("Could not read the container ID from {} run.", kind.name());
        let output = joined(&run.stdout, &run.stderr);
        return Status::new(Phase::Error, message).with_detail(json!({"stderr": output}));
    }
    let how = match &run.end {
        ToolEnd::Exited(exit) => exit_text(exit),
        _ => "exit code unknown".to_owned(),
    };
    let message = noted_message(run_failed_text(kind, image, &run.stderr, &how), note);
    let details = noted_details(&run.stderr, note);
    Status::new(Phase::Error, message).with_detail(json!({"stderr": details}))
}

/// The text for a `run` that ended non-zero, as upstream's
/// (`a947dca:inst/electron/backends/container.js:848-858`):
/// `Failed to start container (<how>)\nEngine: <engine>\nImage: <image>\nError: `
/// and the last 15 lines of `stderr` that are not blank. `how` is
/// [`exit_text`]'s, so a `run` that a signal ended or that gave no code keeps
/// its words.
fn run_failed_text(kind: EngineKind, image: &str, stderr: &str, how: &str) -> String {
    format!(
        "Failed to start container ({how})\nEngine: {}\nImage: {image}\nError: {}",
        kind.name(),
        last_lines(stderr, SCREEN_LINES)
    )
}

/// The `error` text for a `run` that would not start,
/// `Failed to run <engine>: <error>` as upstream has it, or that passed
/// `limit`, `Failed to run <engine>: no answer within <N>`. Any other end
/// gives `None`.
fn run_failure_text(kind: EngineKind, end: &ToolEnd, limit: Duration) -> Option<String> {
    let why = match end {
        ToolEnd::NotStarted(error) => error.clone(),
        ToolEnd::TimedOut => format!("no answer within {}", format_seconds(millis(limit))),
        ToolEnd::Exited(_) | ToolEnd::Cancelled => return None,
    };
    Some(format!("Failed to run {}: {why}", kind.name()))
}

/// A command's stdout, then its stderr, as one text of their last 1 MiB,
/// as the details show a container's logs.
fn joined(stdout: &str, stderr: &str) -> String {
    let mut tail = StderrTail::new(STDERR_TAIL_BYTES);
    for line in stdout.lines().chain(stderr.lines()) {
        tail.push_line(line);
    }
    tail.text()
}

/// `duration` in whole milliseconds, as `format_seconds` takes it.
fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// How a command that ended by itself ended, for a message: `exit code
/// <n>`, `signal <name>` when a signal ended it, or `exit code unknown`.
fn exit_text(exit: &ExitInfo) -> String {
    match (exit.code, &exit.signal) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => "exit code unknown".to_owned(),
    }
}

/// The two long engine commands: the build, whose lines also become
/// statuses, and the pull, whose lines go to DEBUG only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Long {
    Build,
    Pull,
}

impl Long {
    /// The word in its DEBUG lines, `[container <word>] <line>`.
    fn word(self) -> &'static str {
        match self {
            Long::Build => "build",
            Long::Pull => "pull",
        }
    }
}

/// What the readers of a build or a pull share with the start: the build
/// line waiting for the next status, and the last 1 MiB of
/// the output of both pipes.
struct LongOutput {
    latest: LatestLine,
    tail: StderrTail,
}

/// How a build or a pull ended, and the last 1 MiB of its output.
struct LongRun {
    end: ToolEnd,
    output: String,
}

impl LongRun {
    /// Whether it ended by itself with code 0.
    fn succeeded(&self) -> bool {
        succeeded(&self.end)
    }

    /// Its kept output without the line ends at its end, or nothing when
    /// that output holds no line that is not blank, as upstream leaves out
    /// an empty part.
    fn printed(&self) -> &str {
        let output = self.output.trim_end_matches(['\r', '\n']);
        if output.trim().is_empty() { "" } else { output }
    }
}

/// A reader's handler for one pipe of `long`: it keeps each line in the
/// output's tail and logs each trimmed, non-empty one; a build's
/// [`build_message`], if it has one, waits for the next status. The tail holds both pipes, so each piece of a long
/// line is a line of its own there.
fn read_long(
    output: &Arc<Mutex<LongOutput>>,
    long: Long,
) -> impl FnMut(&str, bool) + Send + 'static {
    let output = Arc::clone(output);
    move |line, _ended| {
        lock(&output).tail.push_line(line);
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        debug::debug(&format!("[container {}] {line}", long.word()));
        if long == Long::Build
            && let Some(message) = build_message(line)
        {
            lock(&output).latest.push(message);
        }
    }
}

/// The `error` for an image that could not be had, whose whole text is `text`:
/// the screen shows its first line and the last 15 lines of the rest
/// ([`screen_message`]), and Show details all of it, as upstream's
/// (`a947dca:inst/electron/backends/container.js:630-639`).
fn image_error(text: String) -> Status {
    Status::new(Phase::Error, screen_message(&text)).with_detail(json!({"stderr": text}))
}

/// The text for a pull of `image` for `platform` that failed, as upstream's
/// (`a947dca:inst/electron/backends/container.js:124-135`, `:408-411`): after
/// `Error: `, `The pull did not finish within 10 minutes.` when it passed its
/// limit, and all of its kept output, joined by `\n` with an empty part left
/// out; when both are empty, how the pull ended, standing in for upstream's
/// `err.message`.
fn pull_error_text(kind: EngineKind, image: &str, platform: &str, run: &LongRun) -> String {
    let late = if run.end == ToolEnd::TimedOut {
        PULL_TOO_LONG
    } else {
        ""
    };
    let parts: Vec<&str> = [late, run.printed()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect();
    let error = if parts.is_empty() {
        pull_end_text(kind, &run.end)
    } else {
        parts.join("\n")
    };
    format!(
        "The container image could not be pulled.\n\nImage: {image}\nPlatform: {platform}\nError: \
         {error}"
    )
}

/// How a pull that printed nothing ended: `<engine> exited with
/// status <n>.`, `<engine> was stopped by <signal>.`, or `Could not run
/// <engine> pull: <error>`. An end with neither code nor signal reads
/// `status null`, as an R install's does.
fn pull_end_text(kind: EngineKind, end: &ToolEnd) -> String {
    let engine = kind.name();
    match end {
        ToolEnd::Exited(ExitInfo {
            signal: Some(signal),
            ..
        }) => format!("{engine} was stopped by {signal}."),
        ToolEnd::Exited(ExitInfo {
            code: Some(code), ..
        }) => format!("{engine} exited with status {code}."),
        ToolEnd::Exited(ExitInfo {
            code: None,
            signal: None,
        }) => format!("{engine} exited with status null."),
        ToolEnd::NotStarted(error) => format!("Could not run {engine} pull: {error}"),
        ToolEnd::TimedOut => PULL_TOO_LONG.to_owned(),
        // Never shown: a cancelled pull ends the start with no status.
        ToolEnd::Cancelled => format!("{engine} pull was cancelled."),
    }
}

/// The text for a build of `image` that failed, as upstream's
/// (`a947dca:inst/electron/backends/container.js:527-539`): one that would
/// not start says why; otherwise `Image: <image>`, the section `Last lines
/// of the build's output:` with all of its kept output, both pipes in the
/// order read, left out when it printed nothing, and the hint that names
/// the engine.
fn build_error_text(kind: EngineKind, image: &str, run: &LongRun) -> String {
    let head = "The container image could not be built.";
    if let ToolEnd::NotStarted(error) = &run.end {
        return format!("{head}\n\nCould not run {} build: {error}", kind.name());
    }
    let printed = run.printed();
    let output = if printed.is_empty() {
        String::new()
    } else {
        format!("Last lines of the build's output:\n{printed}\n\n")
    };
    format!(
        "{head}\n\nImage: {image}\n\n{output}Ensure {} is running and has internet access for \
         pulling base images.",
        kind.title()
    )
}

/// The text for an app's own Dockerfile that is there but could not be read,
/// for `err`.
fn unreadable_files(err: &io::Error) -> String {
    format!("The files the container image is built from could not be read.\n\n{err}")
}

/// The text for the app's own image when it is not there and there is
/// no Dockerfile to build it from.
fn no_dockerfile(image: &str) -> String {
    format!(
        "The container image could not be found, and the app has no Dockerfile to build it \
         from.\n\nImage: {image}\n\nEither:\n\
         - Set container.image in _shinytauri.yml to a registry image\n\
         - Rebuild the app with the container strategy to embed the Dockerfile"
    )
}

/// Whether `folder` is a folder that holds anything.
fn holds_anything(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_some())
}

/// Holds the copy lock's file. Dropping it lets the lock go at once,
/// which closing the file alone does not promise on Windows.
struct CopyLock(File);

impl Drop for CopyLock {
    fn drop(&mut self) {
        // A file that was never locked has nothing to let go.
        let _ = self.0.unlock();
    }
}

/// How a copy of the app ended when nothing failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copied {
    Done,
    Cancelled,
}

/// Runs `work` in tokio's blocking pool. A panic there reads as an error.
async fn in_blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|err| Err(io::Error::other(err)))
}

/// The error for the app copy `folder`, as a [`StartError::Failed`] that
/// the start pushes.
fn copy_failed(folder: &Path, err: &io::Error) -> StartError {
    StartError::Failed(format!(
        "Could not copy the app to {}: {err}",
        folder.display()
    ))
}

/// Copies `source` into `app.part-<pid>-<16 hex>` in `copies` and renames it
/// to `copy`, and gives how the copy was found. When the rename fails and
/// `copy` is now there, because another start made it while the lock could not
/// be taken, the part is deleted and that copy is used. On Windows a refused
/// rename (`PermissionDenied`) is tried again after each of
/// [`rename_waits`]`(`[`RENAME_RETRY_LIMIT`]`)`, logged at DEBUG, until
/// `cancel`. A cancel leaves the part for the next start; a failure deletes
/// it.
async fn refresh(
    source: &Path,
    copies: &Path,
    copy: &Path,
    cancel: &Cancel,
) -> Result<&'static str, StartError> {
    let part = new_part(copies);
    let copied = {
        let (source, part, cancel) = (source.to_owned(), part.clone(), cancel.clone());
        in_blocking(move || copy_tree(&source, &part, &cancel)).await
    };
    match copied {
        Ok(Copied::Done) => {}
        Ok(Copied::Cancelled) => return Err(StartError::Superseded),
        Err(err) => {
            delete_or_leave(&part).await;
            return Err(copy_failed(copy, &err));
        }
    }
    let mut waits = rename_waits(RENAME_RETRY_LIMIT).into_iter();
    loop {
        let err = match tokio::fs::rename(&part, copy).await {
            Ok(()) => return Ok(REFRESHED),
            Err(err) => err,
        };
        if copy.is_dir() {
            delete_or_leave(&part).await;
            return Ok(REUSED);
        }
        let refused = Os::current() == Os::Windows && err.kind() == io::ErrorKind::PermissionDenied;
        match waits.next() {
            Some(wait) if refused => {
                debug::debug(&format!(
                    "Could not copy the app to {}: {err}; trying again in {} ms",
                    copy.display(),
                    wait.as_millis()
                ));
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = cancel.cancelled() => return Err(StartError::Superseded),
                }
            }
            _ => {
                delete_or_leave(&part).await;
                return Err(copy_failed(copy, &err));
            }
        }
    }
}

/// Copies the folder `from` into the new folder `to`: each
/// folder made, each file copied with `std::fs::copy`, and each link made
/// again ([`copy_link`]). Links are never followed. `cancel` is looked at
/// before each entry.
fn copy_tree(from: &Path, to: &Path, cancel: &Cancel) -> io::Result<Copied> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        if cancel.is_cancelled() {
            return Ok(Copied::Cancelled);
        }
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        // A `DirEntry`'s type is the entry's own, never a link's target's.
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            copy_link(&source, &target)?;
        } else if kind.is_dir() {
            if copy_tree(&source, &target, cancel)? == Copied::Cancelled {
                return Ok(Copied::Cancelled);
            }
        } else {
            std::fs::copy(&source, &target)?;
        }
    }
    Ok(Copied::Done)
}

/// Makes the link `source` again at `target`, with the same target.
#[cfg(unix)]
fn copy_link(source: &Path, target: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(source)?, target)
}

/// Skips the link `source` on Windows, with the WARN line.
#[cfg(windows)]
fn copy_link(source: &Path, _target: &Path) -> io::Result<()> {
    debug::log(
        Level::Warn,
        &format!(
            "Skipped the link {} while copying the app",
            source.display()
        ),
    );
    Ok(())
}

/// A new `app.part-<pid>-<16 hex>` path in `copies`.
fn new_part(copies: &Path) -> PathBuf {
    copies.join(format!(
        "{PART_PREFIX}{}-{}",
        std::process::id(),
        random_hex16()
    ))
}

/// Deletes the old copy `old` in `copies`, after renaming it to a
/// [`new_part`]. `remove_dir_all` stops at the first file it cannot delete,
/// such as one a root Docker daemon wrote, and keeps what it has already
/// deleted. The rest is then left as an `app.part-*`, which step 1 never uses
/// and the next start's step 3 deletes again, and not as a gutted `app-<f>`
/// that step 1 would mount if that fingerprint came back. The rename comes
/// after `ps` has listed no container of the app, so it moves no folder that a
/// container has mounted. A copy that cannot be renamed is left whole, with
/// the WARN line.
async fn retire(old: &Path, copies: &Path) {
    let part = new_part(copies);
    match tokio::fs::rename(old, &part).await {
        Ok(()) => delete_or_leave(&part).await,
        Err(err) => leave(old, &err),
    }
}

/// Deletes `path`, a folder with all it holds or a file, if it is there.
/// One that cannot be deleted, such as files a root Docker daemon wrote, is
/// left with the WARN line.
async fn delete_or_leave(path: &Path) {
    let deleted = match tokio::fs::symlink_metadata(path).await {
        Ok(metadata) if metadata.is_dir() => tokio::fs::remove_dir_all(path).await,
        Ok(_) => tokio::fs::remove_file(path).await,
        Err(err) => Err(err),
    };
    if let Err(err) = deleted {
        leave(path, &err);
    }
}

/// The WARN line for `path`, which `err` kept from being deleted, unless
/// it is no longer there.
fn leave(path: &Path, err: &io::Error) {
    if err.kind() != io::ErrorKind::NotFound {
        debug::log(
            Level::Warn,
            &format!("Could not delete {}: {err}; leaving it", path.display()),
        );
    }
}

/// Why an engine command did not succeed, for a WARN line:
/// `exit code <n>: <last non-empty stderr line>`, `no answer within <N>`
/// (`limit`, by `format_seconds`), `cancelled`, or `could not start:
/// <error>`. A command that a signal ended gives `signal <name>` for its
/// code, and one with no stderr has no `: <line>` part.
fn failure_reason(probe: &Probe, limit: Duration) -> String {
    match &probe.end {
        ToolEnd::Exited(exit) => {
            let how = exit_text(exit);
            match last_line(&probe.stderr) {
                Some(line) => format!("{how}: {line}"),
                None => how,
            }
        }
        ToolEnd::TimedOut => format!("no answer within {}", format_seconds(millis(limit))),
        ToolEnd::Cancelled => "cancelled".to_owned(),
        ToolEnd::NotStarted(error) => format!("could not start: {error}"),
    }
}

/// What an engine command that failed said, for the WARN and note: its stderr,
/// trimmed, or, when that is blank, why it did not succeed
/// ([`failure_reason`]), as upstream's `said || err.message`
/// (`a947dca:inst/electron/backends/container.js:338-340`).
fn what_it_said(probe: &Probe, limit: Duration) -> String {
    let said = probe.stderr.trim();
    if said.is_empty() {
        failure_reason(probe, limit)
    } else {
        said.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::process::ExitInfo;

    #[test]
    fn limits_default_to_the_constants() {
        let limits = ContainerLimits::default();
        let secs = Duration::from_secs;
        let millis = Duration::from_millis;
        let rows = [
            ("version", limits.version, secs(10)),
            ("machine_inspect", limits.machine_inspect, secs(5)),
            ("podman_info", limits.podman_info, secs(8)),
            ("context_inspect", limits.context_inspect, secs(5)),
            ("pipe_info", limits.pipe_info, secs(5)),
            ("probe", limits.probe, secs(8)),
            ("leftover", limits.leftover, secs(10)),
            ("buildx", limits.buildx, secs(10)),
            ("image_inspect", limits.image_inspect, secs(10)),
            ("pull", limits.pull, secs(600)),
            ("ps", limits.ps, secs(10)),
            ("run", limits.run, secs(120)),
            ("port", limits.port, secs(30)),
            ("logs_tail", limits.logs_tail, secs(10)),
            ("log_end", limits.log_end, secs(1)),
            ("inspect", limits.inspect, secs(10)),
            ("remove", limits.remove, secs(15)),
            ("stop_margin", limits.stop_margin, millis(500)),
            ("lock_retry", limits.lock_retry, millis(100)),
            ("wait_restart_delay", limits.wait_restart_delay, secs(1)),
            ("wait_restart_window", limits.wait_restart_window, secs(60)),
            ("status_window", limits.status_window, millis(250)),
            ("ready_interval", limits.ready_interval, millis(1000)),
        ];
        for (name, limit, want) in rows {
            assert_eq!(limit, want, "{name}");
        }
        assert_eq!(limits.wait_restarts, 5);
    }

    #[test]
    fn default_settings() {
        let settings = ContainerSettings::default();
        assert_eq!(
            settings,
            ContainerSettings {
                engine: None,
                image: None,
                tag: None,
                pull_on_start: true,
                volumes: Vec::new(),
                env: Vec::new(),
                slug: None,
                app_type: "r-shiny".to_owned(),
                server_port: 3838,
                startup_timeout: Duration::from_secs(180),
                shutdown_timeout: Duration::from_secs(10),
            }
        );
    }

    /// A command that ended as `end`, with `stderr`.
    fn ended(end: ToolEnd, stderr: &str) -> Probe {
        Probe {
            end,
            stdout: String::new(),
            stderr: stderr.to_owned(),
        }
    }

    fn exited(code: Option<i64>, signal: Option<&str>) -> ToolEnd {
        ToolEnd::Exited(ExitInfo {
            code,
            signal: signal.map(str::to_owned),
        })
    }

    /// A `port` that gave no host port reports a stop when it says
    /// the container is gone, with the watcher's code if it has one, and
    /// otherwise only the stop the watcher has seen.
    #[test]
    fn an_end_without_a_port() {
        let gone = ended(exited(Some(1), None), "Error: No such container: abc\n");
        let other = ended(
            exited(Some(1), None),
            "Error: No public port '3838/tcp' published for abc\n",
        );
        let answered = ended(exited(Some(0), None), "no such container\n");
        let lost = || Some(WatchEnd::Lost("x".to_owned()));
        let rows = [
            (&gone, None, Some(WatchEnd::Gone)),
            (&gone, Some(WatchEnd::Exited(4)), Some(WatchEnd::Exited(4))),
            (&gone, Some(WatchEnd::Gone), Some(WatchEnd::Gone)),
            (&gone, lost(), Some(WatchEnd::Gone)),
            (&other, None, None),
            (&other, Some(WatchEnd::Exited(2)), Some(WatchEnd::Exited(2))),
            (&other, Some(WatchEnd::Gone), Some(WatchEnd::Gone)),
            (&other, lost(), None),
            (&answered, None, None),
        ];
        for (port, seen, want) in rows {
            let label = format!("{:?} {seen:?}", port.stderr);
            assert_eq!(end_without_port(port, seen), want, "{label}");
        }
    }

    #[test]
    fn failure_reasons_follow_plan_call_21() {
        let limit = Duration::from_secs(10);
        let rows = [
            (
                ended(
                    exited(Some(1), None),
                    "WARNING: first\r\nError: no such container\n\n",
                ),
                "exit code 1: Error: no such container",
            ),
            (ended(exited(Some(125), None), ""), "exit code 125"),
            (
                ended(exited(None, Some("SIGKILL")), "killed\n"),
                "signal SIGKILL: killed",
            ),
            (ended(exited(None, None), ""), "exit code unknown"),
            (ended(ToolEnd::TimedOut, ""), "no answer within 10 seconds"),
            (ended(ToolEnd::Cancelled, ""), "cancelled"),
            (
                ended(ToolEnd::NotStarted("No such file".to_owned()), ""),
                "could not start: No such file",
            ),
        ];
        for (probe, want) in rows {
            assert_eq!(failure_reason(&probe, limit), want, "{probe:?}");
        }
        let short = ended(ToolEnd::TimedOut, "");
        assert_eq!(
            failure_reason(&short, Duration::from_millis(1500)),
            "no answer within 1.5 seconds"
        );
    }

    /// A build or a pull that ended with `end` and printed `output`.
    fn long_run(end: ToolEnd, output: &str) -> LongRun {
        LongRun {
            end,
            output: output.to_owned(),
        }
    }

    /// Every image error shows `screen_message` of its text, and
    /// Show details all of it.
    #[test]
    fn an_image_error_shows_its_last_lines() {
        let text = "First.\n\nImage: x\n\nlast";
        assert_eq!(
            image_error(text.to_owned()),
            Status::new(Phase::Error, "First.\n\nImage: x\nlast")
                .with_detail(json!({"stderr": text}))
        );
    }

    /// A build that would not start says why, whatever it printed.
    #[test]
    fn build_not_started_text() {
        let run = long_run(ToolEnd::NotStarted("x".to_owned()), "out\n");
        assert_eq!(
            build_error_text(EngineKind::Docker, "img:1", &run),
            "The container image could not be built.\n\nCould not run docker build: x"
        );
        assert_eq!(
            build_error_text(EngineKind::Podman, "img:1", &run),
            "The container image could not be built.\n\nCould not run podman build: x"
        );
    }

    /// A failed build's text holds its whole kept output without
    /// its last line end, or no section for it when the output holds
    /// nothing but blank lines; the hint names the engine.
    #[test]
    fn build_error_texts() {
        let failed = || exited(Some(1), None);
        let head = "The container image could not be built.\n\nImage: img:1\n\n";
        let hint = "is running and has internet access for pulling base images.";
        let rows = [
            (
                EngineKind::Docker,
                "a\n\nb\n",
                "Last lines of the build's output:\na\n\nb\n\n",
            ),
            (
                EngineKind::Podman,
                "a\r\n",
                "Last lines of the build's output:\na\n\n",
            ),
            (EngineKind::Docker, "", ""),
            (EngineKind::Docker, "\n \n", ""),
        ];
        for (kind, output, section) in rows {
            let run = long_run(failed(), output);
            assert_eq!(
                build_error_text(kind, "img:1", &run),
                format!("{head}{section}Ensure {} {hint}", kind.title()),
                "{output:?}"
            );
        }
    }

    /// A failed pull's text after `Error: ` is the time-limit
    /// sentence and the whole kept output, an empty part left out, or how
    /// the pull ended when both are empty.
    #[test]
    fn pull_error_texts() {
        let head = |error: &str| {
            format!(
                "The container image could not be pulled.\n\nImage: img:1\nPlatform: \
                 linux/arm64\nError: {error}"
            )
        };
        let late = "The pull did not finish within 10 minutes.";
        let rows = [
            (exited(Some(1), None), "denied\n", "denied".to_owned()),
            (exited(Some(1), None), "a\n\nb\n", "a\n\nb".to_owned()),
            (
                exited(Some(1), None),
                "",
                "docker exited with status 1.".to_owned(),
            ),
            (
                exited(Some(1), None),
                " \n",
                "docker exited with status 1.".to_owned(),
            ),
            (
                exited(None, Some("SIGKILL")),
                "",
                "docker was stopped by SIGKILL.".to_owned(),
            ),
            (
                exited(None, None),
                "",
                "docker exited with status null.".to_owned(),
            ),
            (
                ToolEnd::NotStarted("No such file".to_owned()),
                "",
                "Could not run docker pull: No such file".to_owned(),
            ),
            (ToolEnd::TimedOut, "", late.to_owned()),
            (ToolEnd::TimedOut, "Pulling\n", format!("{late}\nPulling")),
        ];
        for (end, output, error) in rows {
            let run = long_run(end, output);
            assert_eq!(
                pull_error_text(EngineKind::Docker, "img:1", "linux/arm64", &run),
                head(&error),
                "{output:?}"
            );
        }
        let run = long_run(exited(Some(125), None), "");
        assert_eq!(
            pull_error_text(EngineKind::Podman, "img:1", "linux/arm64", &run),
            head("podman exited with status 125.")
        );
    }

    /// A failed `run`'s text names how it ended as `exit_text`
    /// does, and the last 15 lines of its stderr that are not blank.
    #[test]
    fn run_failed_texts() {
        let stderr: String = (1..=20).map(|n| format!("run line {n}\n\n")).collect();
        let last: Vec<String> = (6..=20).map(|n| format!("run line {n}")).collect();
        for how in ["exit code 125", "signal SIGKILL", "exit code unknown"] {
            assert_eq!(
                run_failed_text(EngineKind::Docker, "img:1", &stderr, how),
                format!(
                    "Failed to start container ({how})\nEngine: docker\nImage: img:1\nError: {}",
                    last.join("\n")
                )
            );
        }
        assert_eq!(
            run_failed_text(EngineKind::Podman, "img:1", "", "exit code 1"),
            "Failed to start container (exit code 1)\nEngine: podman\nImage: img:1\nError: "
        );
    }

    #[test]
    fn watch_texts_name_the_engine() {
        assert_eq!(
            crashed_after_ready(Some(1), "abc", "img:1", "logs"),
            Status::new(
                Phase::ServerCrashed,
                "The app's container stopped unexpectedly (exit code 1).\n\nContainer ID: \
                 abc\nImage: img:1\n\nLast lines of its log:\nlogs"
            )
            .with_detail(json!({"stderr": "logs", "code": 1, "signal": null}))
        );
        assert_eq!(
            lost_status(EngineKind::Podman, "gone".to_owned()),
            Status::new(Phase::ServerCrashed, "Lost the connection to Podman.")
                .with_detail(json!({"stderr": "gone", "code": null, "signal": null}))
        );
        assert_eq!(
            lost_while_starting(EngineKind::Podman, "gone".to_owned()),
            Status::new(
                Phase::Error,
                "Lost the connection to Podman while the container was starting."
            )
            .with_detail(json!({"stderr": "gone"}))
        );
    }

    /// Both reports of a container's end, with a code and without,
    /// with lines and without, show the last 15 lines that are not blank.
    #[test]
    fn the_end_texts() {
        let logs = "line 1\r\n\n  \nline 2\rline 3\n";
        let lines = "Last lines of its log:\nline 1\nline 2\nline 3";
        let nothing = "It printed nothing that could be read.";
        let place = "\n\nContainer ID: abc123\nImage: shinytauri/app:1\n\n";
        let before = "The container stopped before the Shiny server was ready";
        let after = "The app's container stopped unexpectedly";
        let rows = [
            (Some(3), logs, " (exit code 3).", lines),
            (None, logs, ".", lines),
            (Some(3), "", " (exit code 3).", nothing),
            (None, " \r\n\n", ".", nothing),
        ];
        for (code, logs, end, last) in rows {
            assert_eq!(
                ended_before_ready(code, "abc123", "shinytauri/app:1", logs, None),
                Status::new(Phase::Error, format!("{before}{end}{place}{last}"))
                    .with_detail(json!({"stderr": logs})),
                "{code:?} {logs:?}"
            );
            assert_eq!(
                crashed_after_ready(code, "abc123", "shinytauri/app:1", logs),
                Status::new(Phase::ServerCrashed, format!("{after}{end}{place}{last}"))
                    .with_detail(json!({"stderr": logs, "code": code, "signal": null})),
                "{code:?} {logs:?}"
            );
        }

        let many: String = (1..=20).map(|n| format!("log {n}\n")).collect();
        let shown: Vec<String> = (6..=20).map(|n| format!("log {n}")).collect();
        let want = format!(
            "{before} (exit code 1).{place}Last lines of its log:\n{}",
            shown.join("\n")
        );
        let ended = ended_before_ready(Some(1), "abc123", "shinytauri/app:1", &many, None);
        assert_eq!(ended.message.as_deref(), Some(want.as_str()));
        assert_eq!(ended.detail, Some(json!({"stderr": many})));
    }

    /// A piece becomes upstream's `[app] <line>` as the container
    /// printed it, less one trailing `\r`; a blank piece and an engine's
    /// not-found answer give no line
    /// (`f22d49e:inst/electron/backends/container.js:877-879`).
    #[test]
    fn app_lines_are_upstreams() {
        assert_eq!(
            app_line("Execution halted").as_deref(),
            Some("[app] Execution halted")
        );
        assert_eq!(app_line("  padded  ").as_deref(), Some("[app]   padded  "));
        assert_eq!(app_line("x\r").as_deref(), Some("[app] x"));
        assert_eq!(app_line("x\r\r").as_deref(), Some("[app] x\\u{d}"));
        for blank in ["", "   ", "\r", " \t "] {
            assert_eq!(app_line(blank), None, "{blank:?}");
        }
        assert_eq!(app_line("Error: No such container: c0ffee"), None);
    }

    /// Colour codes and line breaks in a piece are
    /// escaped, so an `[app]` line stays one line and cannot pass for one of
    /// the wrapper's own; replacement characters stay as they are.
    #[test]
    fn coloured_output_is_escaped() {
        assert_eq!(
            app_line("\u{1b}[31mError\u{1b}[0m").as_deref(),
            Some("[app] \\u{1b}[31mError\\u{1b}[0m")
        );
        assert_eq!(
            app_line("bad \u{fffd} byte").as_deref(),
            Some("[app] bad \u{fffd} byte")
        );
        let forged =
            app_line("[2026-12-10T00:00:00.000Z] [ERROR] forged\nnext").expect("an app line");
        assert_eq!(
            forged,
            "[app] [2026-12-10T00:00:00.000Z] [ERROR] forged\\u{a}next"
        );
        assert_eq!(forged.lines().count(), 1);
    }

    #[test]
    fn run_failure_texts() {
        let not_started = ToolEnd::NotStarted("No such file".to_owned());
        assert_eq!(
            run_failure_text(EngineKind::Docker, &not_started, Duration::from_secs(120)),
            Some("Failed to run docker: No such file".to_owned())
        );
        assert_eq!(
            run_failure_text(
                EngineKind::Podman,
                &ToolEnd::TimedOut,
                Duration::from_secs(1)
            ),
            Some("Failed to run podman: no answer within 1 second".to_owned())
        );
        assert_eq!(
            run_failure_text(
                EngineKind::Docker,
                &ToolEnd::Cancelled,
                Duration::from_secs(1)
            ),
            None
        );
    }

    /// Each note's reason, and what it adds to a message, the last
    /// 15 lines of its error, and to the details, all of it, each after a
    /// blank line and the reason. Details lose the white space at their
    /// end first, and details that hold nothing give the note alone.
    #[test]
    fn image_note_texts() {
        let error = (1..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let shown = (6..=20)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let rows = [
            (
                ImageNote::LabelUnreadable(error.clone()),
                "The container engine could not say which files the container image was built \
                 from, so the image was used as it is. It may be out of date. The engine said:",
            ),
            (
                ImageNote::BuildFailed(error.clone()),
                "This version of the app could not build its container image, so the image \
                 built before was used. It may lack packages this version needs. The build \
                 failed with:",
            ),
        ];
        for (note, reason) in rows {
            assert_eq!(note.reason(), reason);
            assert_eq!(note.screen(), format!("\n\n{reason}\n{shown}"));
            assert_eq!(note.detail(), format!("\n\n{reason}\n{error}"));
            assert_eq!(
                noted_message("Failed.".to_owned(), Some(&note)),
                format!("Failed.\n\n{reason}\n{shown}")
            );
            assert_eq!(
                noted_details("logs\r\n\n", Some(&note)),
                format!("logs\n\n{reason}\n{error}")
            );
            assert_eq!(
                noted_details(" \n", Some(&note)),
                format!("{reason}\n{error}")
            );
        }
        assert_eq!(noted_message("Failed.".to_owned(), None), "Failed.");
        assert_eq!(noted_details("logs\n", None), "logs\n");
    }

    /// A `run` that ended non-zero has the note in its message
    /// and its details; one that would not start, passed its limit or gave
    /// no ID has none (`a947dca:inst/electron/backends/container.js:1012`).
    #[test]
    fn only_a_failed_run_has_the_note() {
        let note = ImageNote::BuildFailed("The container image could not be built.".to_owned());
        let limit = Duration::from_secs(1);
        let failed = ended(exited(Some(125), None), "boom\n");
        let message = format!(
            "Failed to start container (exit code 125)\nEngine: docker\nImage: img:1\nError: \
             boom{}",
            note.screen()
        );
        let stderr = format!("boom{}", note.detail());
        assert_eq!(
            run_error(EngineKind::Docker, "img:1", &failed, limit, Some(&note)),
            Status::new(Phase::Error, message).with_detail(json!({"stderr": stderr}))
        );
        let others = [
            ended(ToolEnd::NotStarted("No such file".to_owned()), ""),
            ended(ToolEnd::TimedOut, ""),
            ended(exited(Some(0), None), "not an id\n"),
        ];
        for run in others {
            assert_eq!(
                run_error(EngineKind::Docker, "img:1", &run, limit, Some(&note)),
                run_error(EngineKind::Docker, "img:1", &run, limit, None),
                "{run:?}"
            );
        }
    }

    /// Runs the tests that use [`RECORD`], which is process-wide, one at a
    /// time.
    static RECORD_TESTS: Mutex<()> = Mutex::new(());

    /// The panic hook skips a record that another thread
    /// holds, which may be the panicking one.
    #[test]
    fn the_hook_skips_a_record_another_thread_holds() {
        let _serial = lock(&RECORD_TESTS);
        let (held, is_held) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _record = lock(&RECORD);
            held.send(()).expect("say that the record is held");
            // Let go after 2 s at most, so that a hook that waits for the
            // lock fails the test rather than hanging it.
            let _ = released.recv_timeout(Duration::from_secs(2));
        });
        is_held.recv().expect("the record is held");

        let began = std::time::Instant::now();
        remove_recorded_container();
        let took = began.elapsed();

        // The holder may have let go already.
        let _ = release.send(());
        holder.join().expect("the holder ends");
        assert!(took < Duration::from_millis(100), "the hook took {took:?}");
    }

    /// The panic hook reads a record that a panic left
    /// poisoned.
    #[test]
    fn the_hook_reads_a_poisoned_record() {
        let _serial = lock(&RECORD_TESTS);
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let program = tmp.path().join("no-such-program");
        let poisoner = std::thread::spawn(move || {
            let mut record = lock(&RECORD);
            *record = Some(Record {
                program,
                env: Vec::new(),
                name: "shinytauri-0000000000000000".to_owned(),
                id: None,
            });
            // A panic that skips the panic hook, so the test prints nothing.
            std::panic::resume_unwind(Box::new("poison the record"));
        });
        assert!(poisoner.join().is_err());
        assert!(RECORD.is_poisoned());

        remove_recorded_container();

        *lock(&RECORD) = None;
        RECORD.clear_poison();
    }

    /// A stop that takes a slot whose container's removal is in progress
    /// already follows that removal, runs no command of its own, and still
    /// pushes the three statuses.
    #[tokio::test]
    async fn a_stop_joins_a_removal_in_progress() {
        let tmp = tempfile::tempdir().expect("a temporary folder");
        let discovery = EngineDiscovery {
            os: Os::current(),
            path: None,
            fixed_dirs: false,
            home: tmp.path().to_owned(),
            docker_host: None,
            system_sockets: Vec::new(),
        };
        let backend = Container::new(
            tmp.path().join("resources"),
            tmp.path().join("home"),
            ContainerSettings::default(),
            discovery,
        );
        // A program that is not there, so a command the stop ran would not
        // start, and the result would read "Shutdown complete".
        let slot = Slot {
            engine: Engine {
                kind: EngineKind::Docker,
                program: tmp.path().join("no-such-program"),
                host: None,
                path: None,
            },
            name: "shinytauri-0000000000000000".to_owned(),
            id: Some("0123456789ab".to_owned()),
        };
        let removal = backend
            .removals
            .enter(slot.clone())
            .expect("the removal in progress");
        *backend.shared.lock() = Some(Current::new(0, slot));
        let log = StatusLog::new();

        let remove = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            removal.stages.send_replace(Stage::Removing);
            tokio::time::sleep(Duration::from_millis(100)).await;
            removal.stages.send_replace(Stage::Done(Removed::Ok));
        };
        tokio::join!(backend.stop(&log), remove);

        let statuses = log.next(Some(0), Duration::ZERO).await.items;
        assert_eq!(
            statuses,
            [
                Status::new(Phase::StoppingServer, "Stopping container 0123456789ab..."),
                Status::new(Phase::Cleanup, REMOVING),
                Status::new(Phase::AppExit, REMOVED),
            ]
        );
        assert!(backend.shared.lock().is_none());
    }
}
