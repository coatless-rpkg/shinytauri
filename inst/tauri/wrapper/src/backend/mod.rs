//! The backends that serve the app, and what the controller does with their
//! start results.

pub mod container;
pub mod generation;
pub mod native;
pub mod native_py;
pub mod native_r;
pub mod shinylive;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{BackendKind, ShellConfig};
use crate::engine::EngineDiscovery;
use crate::instance::InstanceTag;
use crate::process::ChildSpec;
use crate::prompt::{Delivery, LifecycleAction, Presets, PromptKind, Prompts, Source};
use crate::status::{Phase, Status, StatusLog};

use container::{Container, ContainerSettings, app_line_sink};
use native::Settings;
use native_py::{NativePy, PyDiscovery};
use native_r::{NativeR, RDiscovery};
use shinylive::Shinylive;

/// Why a start gave no port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// A newer start or a stop took over. Nothing more is pushed.
    Superseded,
    /// A terminal status (`error` or `server_crashed`) has been pushed.
    Reported,
    /// No terminal status has been pushed yet; the caller pushes `error` with
    /// this text.
    Failed(String),
}

/// The status the controller pushes for a failed start: `error` with the
/// text of a [`StartError::Failed`], and nothing for the others.
pub fn failure_status(e: &StartError) -> Option<Status> {
    match e {
        StartError::Failed(msg) => Some(Status::new(Phase::Error, msg.clone())),
        StartError::Reported | StartError::Superseded => None,
    }
}

/// What Resource Usage reads of the app's server. `label` names
/// the server's row: `R server`, `Python server` or `Container`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageTarget {
    /// No server of its own, so no row: a shinylive app, whose files the
    /// wrapper serves itself, or a suite at its launcher.
    None,
    /// The server is not ready, or has stopped.
    NotServing(&'static str),
    /// The process that became ready, the root of the server's tree.
    Process { label: &'static str, pid: u32 },
    /// The container `id` that became ready, and the engine's `stats`
    /// command that reads it.
    Container {
        label: &'static str,
        spec: ChildSpec,
        id: String,
    },
}

/// Where each backend looks for its runtime or engine. Tests point them at
/// the fakes, as the suite controller's tests do.
#[derive(Clone, Debug)]
pub struct Discoveries {
    pub r: RDiscovery,
    pub py: PyDiscovery,
    pub engine: EngineDiscovery,
}

impl Discoveries {
    /// This system's R, Python and container engine.
    pub fn system() -> Discoveries {
        Discoveries {
            r: RDiscovery::system(),
            py: PyDiscovery::system(),
            engine: EngineDiscovery::system(),
        }
    }
}

/// The backend that serves the app.
#[allow(
    clippy::large_enum_variant,
    reason = "an app makes one backend and keeps it behind an Arc"
)]
pub enum Backend {
    NativeR(NativeR),
    NativePy(NativePy),
    Shinylive(Shinylive),
    Container(Container),
}

impl Backend {
    /// The backend that `cfg` names, for the app in `<resources>/app`, with
    /// `home` as the wrapper home and this system's discoveries.
    pub fn new(cfg: &ShellConfig, resources: &Path, home: &Path) -> Backend {
        let app = resources.join("app");
        Backend::for_app(cfg, &app, resources, home, &Discoveries::system(), false)
    }

    /// The backend that `cfg` names for the app in `app`, with `resources`
    /// as the resources folder, never `app`'s parent, `home` as the wrapper
    /// home, and the runtime or engine found through `discoveries`.
    /// `suite` says the app is one of a suite's. A container
    /// backend serves `<resources>/app`, or the app each
    /// [`Container::start_app`] is given.
    pub fn for_app(
        cfg: &ShellConfig,
        app: &Path,
        resources: &Path,
        home: &Path,
        discoveries: &Discoveries,
        suite: bool,
    ) -> Backend {
        let startup_timeout = Duration::from_millis(cfg.backend_config.startup_timeout_ms());
        let settings = Settings {
            suite,
            ..Settings::from_config(cfg)
        };
        match cfg.backend {
            BackendKind::NativeR => Backend::NativeR(
                NativeR::new(
                    app.to_path_buf(),
                    cfg.server_port,
                    startup_timeout,
                    discoveries.r.clone(),
                )
                .with_resources(resources.to_path_buf())
                .with_home(home.to_path_buf())
                .with_settings(settings),
            ),
            BackendKind::NativePy => Backend::NativePy(
                NativePy::new(
                    app.to_path_buf(),
                    cfg.server_port,
                    startup_timeout,
                    discoveries.py.clone(),
                )
                .with_resources(resources.to_path_buf())
                .with_home(home.to_path_buf())
                .with_settings(settings),
            ),
            BackendKind::Shinylive => Backend::Shinylive(Shinylive::new(app.to_path_buf())),
            BackendKind::Container => Backend::Container(Container::new(
                resources.to_path_buf(),
                home.to_path_buf(),
                ContainerSettings::from_config(cfg),
                discoveries.engine.clone(),
            )),
        }
    }

    /// The same backend, whose prompts `answers` answer in turn: a
    /// single app's list, which no other backend shares.
    pub fn with_answers(self, answers: Vec<LifecycleAction>) -> Backend {
        self.with_presets(Presets::new(answers))
    }

    /// The same backend for the run's instance `tag`. Only a container backend changes: its containers carry the
    /// instance's label, and under the lock its first start removes those
    /// left behind ([`Container::with_instance`]).
    pub fn with_instance(self, tag: Option<InstanceTag>) -> Backend {
        match self {
            Backend::Container(c) => Backend::Container(c.with_instance(tag)),
            other => other,
        }
    }

    /// The same backend, whose prompts take their answers from `presets`,
    /// which the suite controller and other backends may share.
    /// Shinylive and the container have no prompt and ignore them.
    pub fn with_presets(self, presets: Presets) -> Backend {
        match self {
            Backend::NativeR(r) => Backend::NativeR(r.with_prompts(Prompts::with_presets(presets))),
            Backend::NativePy(py) => {
                Backend::NativePy(py.with_prompts(Prompts::with_presets(presets)))
            }
            Backend::Shinylive(s) => Backend::Shinylive(s),
            Backend::Container(c) => Backend::Container(c),
        }
    }

    /// The same backend, whose container's output goes to the log as
    /// `[app]` lines ([`app_line_sink`]). Only a container backend
    /// changes: R's and Python's output stays out of the log.
    pub fn with_app_output(self) -> Backend {
        match self {
            Backend::Container(c) => Backend::Container(c.with_line_sink(app_line_sink())),
            other => other,
        }
    }

    /// Hands an answer to the prompt waiting, if any.
    pub fn answer(&self, action: LifecycleAction, source: Source) -> Delivery {
        match self {
            Backend::NativeR(r) => r.answer(action, source),
            Backend::NativePy(py) => py.answer(action, source),
            Backend::Shinylive(_) | Backend::Container(_) => Delivery::NoPrompt,
        }
    }

    /// The kind and start generation of the prompt waiting, if any.
    pub fn pending(&self) -> Option<(PromptKind, u64)> {
        match self {
            Backend::NativeR(r) => r.pending(),
            Backend::NativePy(py) => py.pending(),
            Backend::Shinylive(_) | Backend::Container(_) => None,
        }
    }

    /// Starts the app's server and gives its port once it answers.
    pub async fn start(&self, log: Arc<StatusLog>) -> Result<u16, StartError> {
        match self {
            Backend::NativeR(r) => r.start(log).await,
            Backend::NativePy(py) => py.start(log).await,
            Backend::Shinylive(s) => s.start(log).await,
            Backend::Container(c) => c.start(log).await,
        }
    }

    /// Stops the server, and any start still running.
    pub async fn stop(&self, log: &Arc<StatusLog>) {
        match self {
            Backend::NativeR(r) => r.stop(log).await,
            Backend::NativePy(py) => py.stop(log).await,
            Backend::Shinylive(s) => s.stop(log).await,
            Backend::Container(c) => c.stop(log).await,
        }
    }

    /// Whether the app's server runs: an R or Python process, a bound
    /// shinylive server, or a container with an ID.
    pub fn is_running(&self) -> bool {
        match self {
            Backend::NativeR(r) => r.is_running(),
            Backend::NativePy(py) => py.is_running(),
            Backend::Shinylive(s) => s.is_running(),
            Backend::Container(c) => c.is_running(),
        }
    }

    /// What Resource Usage reads now: the server that became
    /// ready, until a stop, the next start or its end.
    pub fn usage_target(&self) -> UsageTarget {
        match self {
            Backend::NativeR(r) => r.usage_target(),
            Backend::NativePy(py) => py.usage_target(),
            Backend::Shinylive(_) => UsageTarget::None,
            Backend::Container(c) => c.usage_target(),
        }
    }
}

/// Retry from the shell page: stop the backend only when it
/// runs, mark the log, show the shell page, then start again.
///
/// The order matters. Marking before the stop would replay the stop's
/// statuses into the new page, and starting before the mark would drop the
/// new start's first statuses.
pub async fn retry(
    backend: &Backend,
    log: Arc<StatusLog>,
    show_shell: impl FnOnce(),
) -> Result<u16, StartError> {
    if backend.is_running() {
        backend.stop(&log).await;
    }
    log.mark_shell_load();
    show_shell();
    backend.start(log).await
}

#[cfg(test)]
#[path = "../unit_tests/backend.rs"]
mod tests;
