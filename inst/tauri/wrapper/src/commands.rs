//! The two commands the shell pages call: `lifecycle_next`, the long
//! poll for statuses, and `lifecycle_action`, the pages' buttons, whose
//! prompt answers go to the backend and whose picks, Back and Retry go
//! to a suite's controller. After a window crash, Retry first tries
//! the crashed app page. And the one the Resource Usage page calls:
//! `usage_next`, the long poll for readings.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{Manager, State, Webview, Wry};
use url::Url;

use crate::app::{self, AppState};
use crate::backend::{self, Backend};
use crate::crash::{RetryStep, retry_crashed};
use crate::debug::{self, Level};
use crate::prompt::{Delivery, Source};
use crate::shell::{self, LAUNCHER_PAGE, LIFECYCLE_PAGE, MAIN_LABEL};
use crate::status::{Batch, LONG_POLL, Phase, Status};
use crate::suite::{Sender, Suite};
use crate::urls::{is_trusted_sender, shorten_for_log};
use crate::usage_window::{self, Readings};

/// A button on a shell page; it lives with the prompt code.
pub use crate::prompt::LifecycleAction;

/// The answer to a call from a page that may not make it.
pub const NOT_ALLOWED: &str = "not allowed";

/// The statuses after `after`, or the replay when it is `None`; waits up to
/// [`LONG_POLL`] for one.
#[tauri::command]
pub async fn lifecycle_next(
    webview: Webview,
    state: State<'_, AppState>,
    after: Option<u64>,
) -> Result<Batch, String> {
    let url = trusted_sender(&webview, &state)?;
    let began = Instant::now();
    let batch = state.log.next(after, LONG_POLL).await;
    debug::debug(&ipc_line(after, &batch, began.elapsed(), url.as_str()));
    Ok(batch)
}

/// Acts on a button. A failure writes ERROR `IPC action failed: <msg>`,
/// pushes `error` `Internal error handling action: <msg>` and is returned too.
#[tauri::command]
pub async fn lifecycle_action(
    webview: Webview,
    state: State<'_, AppState>,
    action: LifecycleAction,
) -> Result<(), String> {
    let url = trusted_sender(&webview, &state)?;
    // The servers stay stopped while an update installs.
    if state.install_gate.closed() && action != LifecycleAction::Quit {
        return Ok(());
    }
    act(&webview, &state, &url, action).inspect_err(|msg| action_failed(&state, msg))
}

/// The newest reading after `after`, or the newest of all when it is `None`;
/// waits up to [`LONG_POLL`] for one. Only the Resource Usage
/// window's own page gets an answer.
#[tauri::command]
pub async fn usage_next(
    webview: Webview,
    state: State<'_, AppState>,
    after: Option<u64>,
) -> Result<Readings, String> {
    let url = webview.url().ok();
    let allowed = |url: &Url| may_read_usage(webview.label(), url, cfg!(windows));
    if !url.as_ref().is_some_and(allowed) {
        shell::warn_and_debug(&ignored_line(url.as_ref()));
        return Err(NOT_ALLOWED.to_string());
    }
    Ok(state.usage.next(after).await)
}

/// Whether the page at `url` in the window `label` may ask for readings: the
/// Resource Usage window's own page, query and fragment aside.
fn may_read_usage(label: &str, url: &Url, windows: bool) -> bool {
    label == usage_window::LABEL && shell::is_shell_page(url, usage_window::PAGE, windows)
}

/// Reports an action that failed with `msg`: ERROR `IPC action failed:
/// <msg>`, and `error` `Internal error handling action: <msg>` pushed.
fn action_failed(state: &AppState, msg: &str) {
    debug::log(Level::Error, &action_failed_line(msg));
    state.log.push(Status::new(
        Phase::Error,
        format!("Internal error handling action: {msg}"),
    ));
}

/// The WARN line for a control action from a page that may not send one,
/// its address cut.
pub fn ignored_line(from: Option<&Url>) -> String {
    match from {
        Some(url) => format!(
            "Ignored a control action from {}",
            shorten_for_log(url.as_str())
        ),
        None => "Ignored a control action from an unknown page".to_owned(),
    }
}

/// The ERROR line for an action that failed.
pub fn action_failed_line(msg: &str) -> String {
    format!("IPC action failed: {msg}")
}

/// The debug line for one `lifecycle_next` reply, such as `ipc lifecycle_next
/// after=null seq=3 items=2 waited=12ms phases=finding_runtime,error from
/// tauri://localhost/lifecycle.html`.
pub fn ipc_line(after: Option<u64>, batch: &Batch, waited: Duration, url: &str) -> String {
    let after = after.map_or_else(|| "null".to_string(), |a| a.to_string());
    let phases: Vec<&str> = batch.items.iter().map(|s| s.phase.as_str()).collect();
    format!(
        "ipc lifecycle_next after={after} seq={} items={} waited={}ms phases={} from {url}",
        batch.seq,
        batch.items.len(),
        waited.as_millis(),
        phases.join(",")
    )
}

/// How a refused call is logged: WARN, unless the window's address is
/// read and the main window's last committed page, `committed`, is still a
/// shell page. Then the call is that page's own, sent while the window
/// moves on to the app page, whose address `webview.url()` already gives
/// before the app page commits; the shell page's last `lifecycle_next` meets
/// this at every such move. Tauri lets only the bundled shell pages call
/// these commands (`capabilities/shell-pages.json`), so no other page can
/// send it. It is refused all the same, with the debug line only.
pub fn refusal_level(
    label: &str,
    window_url: Option<&Url>,
    committed: Option<&Url>,
    shell_urls: &[Url],
) -> Level {
    match (window_url, committed) {
        (Some(_), Some(page)) if is_trusted_sender(label, page, shell_urls) => Level::Debug,
        _ => Level::Warn,
    }
}

/// The sender's URL when the call comes from a shell page in the main window. Anything else, a URL that cannot be read included, is logged and
/// refused: at WARN, or at DEBUG only for the shell page the window is
/// leaving ([`refusal_level`]).
fn trusted_sender(webview: &Webview, state: &AppState) -> Result<Url, String> {
    let url = webview.url().ok();
    if let Some(url) = &url
        && is_trusted_sender(webview.label(), url, &state.shell_urls)
    {
        return Ok(url.clone());
    }
    let line = ignored_line(url.as_ref());
    let committed = state.session.top_page();
    if refusal_level(
        webview.label(),
        url.as_ref(),
        committed.as_ref(),
        &state.shell_urls,
    ) == Level::Warn
    {
        debug::log(Level::Warn, &line);
    }
    debug::debug(&line);
    Err(NOT_ALLOWED.to_string())
}

/// What runs the app: a single app's backend, a suite's controller, or
/// nothing, after settings, preset answers or a manifest that could not be
/// read.
#[derive(Clone, Copy)]
pub enum Runner<'a> {
    /// A single app's backend.
    Single(&'a Backend),
    /// A suite's controller.
    Suite(&'a Arc<Suite>),
    /// Nothing: the settings error is shown.
    Refused,
}

impl<'a> Runner<'a> {
    /// The runner of `state`: its backend, else its suite.
    fn of(state: &'a AppState) -> Runner<'a> {
        match (&state.backend, &state.suite) {
            (Some(backend), _) => Runner::Single(backend),
            (None, Some(suite)) => Runner::Suite(suite),
            (None, None) => Runner::Refused,
        }
    }
}

/// Where a button goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    /// Stop if running, show the shell page and start again; with no
    /// backend, show the settings error again.
    Retry,
    /// Exit the app.
    Quit,
    /// An answer to a prompt, handed to the backend, and what became of it.
    Answer(Delivery),
    /// A pick, Back or Retry, for the suite's controller.
    Suite,
    /// A suite's action in a single app, dropped.
    SuitesOnly,
    /// A suite's action after a refusal, when no controller runs, dropped.
    NoSuite,
}

/// Routes `action`: `install`, `skip_install` and
/// `select_runtime` go to the prompt of the backend, or of a suite's
/// current pick, which drops an answer that no prompt waits for, as it is
/// dropped when nothing runs. In a suite, `select_app`, `back_to_launcher`
/// and `retry` go to the controller; elsewhere `select_app` and
/// `back_to_launcher` are dropped. Needs no window, so tests can call it.
pub fn route(runner: Runner<'_>, action: &LifecycleAction) -> Routed {
    match action {
        LifecycleAction::Quit => Routed::Quit,
        LifecycleAction::Retry => match runner {
            Runner::Suite(_) => Routed::Suite,
            Runner::Single(_) | Runner::Refused => Routed::Retry,
        },
        LifecycleAction::SelectApp { .. } | LifecycleAction::BackToLauncher => match runner {
            Runner::Suite(_) => Routed::Suite,
            Runner::Single(_) => Routed::SuitesOnly,
            Runner::Refused => Routed::NoSuite,
        },
        LifecycleAction::Install { .. }
        | LifecycleAction::SkipInstall
        | LifecycleAction::SelectRuntime { .. } => Routed::Answer(match runner {
            Runner::Single(backend) => backend.answer(action.clone(), Source::Page),
            Runner::Suite(suite) => suite.answer(action.clone(), Source::Page),
            Runner::Refused => Delivery::NoPrompt,
        }),
    }
}

/// The INFO line for the action `name` routed as `routed`, when it changed
/// nothing: an answer no prompt took, or a suite's action in a single
/// app or after a refusal.
fn routed_line(name: &str, routed: Routed) -> Option<String> {
    match routed {
        Routed::Answer(Delivery::NoPrompt) => Some(format!(
            "lifecycle_action {name}: no prompt is waiting; ignored"
        )),
        Routed::Answer(Delivery::OtherKind) => Some(format!(
            "lifecycle_action {name}: the prompt waiting is for another step; ignored"
        )),
        Routed::SuitesOnly => Some(format!(
            "lifecycle action {name} applies to suites only; ignored"
        )),
        Routed::NoSuite => Some(format!(
            "lifecycle action {name}: no suite is running; ignored"
        )),
        Routed::Answer(Delivery::Delivered) | Routed::Retry | Routed::Quit | Routed::Suite => None,
    }
}

/// Where a call from the shell page at `url` comes from, for a suite's
/// controller: the launcher, or another shell page.
pub fn sender_of(url: &Url, windows: bool) -> Sender {
    if shell::is_shell_page(url, LAUNCHER_PAGE, windows) {
        Sender::Launcher
    } else {
        Sender::OtherPage
    }
}

/// Whether `action` forgets the crashed app address: a pick or Back leaves
/// the crashed app behind.
pub fn forgets_crashed_address(action: &LifecycleAction) -> bool {
    matches!(
        action,
        LifecycleAction::SelectApp { .. } | LifecycleAction::BackToLauncher
    )
}

/// Acts on `action`, sent from the shell page at `url`. A pick or Back
/// forgets the crashed app address first, and Retry with one recorded
/// tries the crashed page before it starts again.
fn act(
    webview: &Webview,
    state: &AppState,
    url: &Url,
    action: LifecycleAction,
) -> Result<(), String> {
    if forgets_crashed_address(&action) {
        state.session.clear_crashed_app_url();
    }
    let runner = Runner::of(state);
    let routed = route(runner, &action);
    if let Some(line) = routed_line(action.name(), routed) {
        debug::log(Level::Info, &line);
        debug::debug(&line);
    }
    let sender = sender_of(url, cfg!(windows));
    if action == LifecycleAction::Retry && state.session.crashed_app_url().is_some() {
        retry_after_crash(webview, state, sender);
        return Ok(());
    }
    follow_route(webview, state, sender, action, routed)
}

/// Does what `route` gave for `action`, sent by `sender`.
fn follow_route(
    webview: &Webview,
    state: &AppState,
    sender: Sender,
    action: LifecycleAction,
    routed: Routed,
) -> Result<(), String> {
    match routed {
        Routed::Retry => retry(webview, state),
        Routed::Quit => {
            webview.app_handle().exit(0);
            Ok(())
        }
        Routed::Suite => {
            if let Runner::Suite(suite) = Runner::of(state) {
                suite.act(action, sender);
            }
            Ok(())
        }
        Routed::Answer(_) | Routed::SuitesOnly | Routed::NoSuite => Ok(()),
    }
}

/// Retry after a window crash, in a task: when the crashed page's
/// server answers, the session's shell loads that page again and the
/// address stays; when it does not, the address is forgotten and Retry
/// runs as it does with no crash, for a single app or a suite, whose
/// shared shinylive server it leaves alone; while the app quits, nothing.
fn retry_after_crash(webview: &Webview, state: &AppState, sender: Sender) {
    let (webview, session) = (webview.clone(), Arc::clone(&state.session));
    tauri::async_runtime::spawn(async move {
        let quitting = || session.quitting();
        let Some((step, url)) = retry_crashed(&session, quitting).await else {
            return;
        };
        match step {
            RetryStep::LoadCrashed => {
                if let Some(shell) = session.shell() {
                    shell.load_app(&url);
                }
            }
            RetryStep::Restart => {
                // The task cannot borrow the command's state, so it asks the
                // app for its own.
                let state = webview.state::<AppState>();
                let action = LifecycleAction::Retry;
                let routed = route(Runner::of(&state), &action);
                if let Err(msg) = follow_route(&webview, &state, sender, action, routed) {
                    action_failed(&state, &msg);
                }
            }
            RetryStep::Nothing => {}
        }
    });
}

/// Retry. With a backend, a task stops it if it runs, shows
/// the shell page and starts again, and the controller handles the result.
/// Without one, the page loads again with the settings error.
pub(crate) fn retry(app: &impl Manager<Wry>, state: &AppState) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_LABEL)
        .ok_or_else(|| "the main window is gone".to_string())?;
    let Some(backend) = &state.backend else {
        state.log.mark_shell_load();
        shell::show_shell(&window, state, LIFECYCLE_PAGE).map_err(|e| e.to_string())?;
        if let Some(error) = &state.settings_error {
            state.log.push(Status::new(Phase::Error, error.clone()));
        }
        return Ok(());
    };
    let backend = Arc::clone(backend);
    let log = Arc::clone(&state.log);
    let shell_window = window.clone();
    let task = tauri::async_runtime::spawn(async move {
        backend::retry(&backend, log, move || {
            // The task cannot borrow the command's state, so it asks the
            // app for its own.
            let state = shell_window.state::<AppState>();
            if let Err(e) = shell::show_shell(&shell_window, &state, LIFECYCLE_PAGE) {
                debug::log(Level::Error, &format!("Could not show the shell page: {e}"));
            }
        })
        .await
    });
    app::follow_start(window, task, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps_manifest::parse_apps_manifest;
    use crate::backend::Discoveries;
    use crate::backend::native_r::{NativeR, RDiscovery};
    use crate::backend::shinylive::Shinylive;
    use crate::prompt::{Presets, PromptKind, Prompts};
    use crate::shell::LAUNCHER_PAGE;
    use crate::status::{Batch, Phase, Status, StatusLog};
    use crate::suite::{Suite, SuiteParts};
    use crate::urls::{NavPolicy, shell_page_url};
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;

    /// A native R backend whose prompt is `prompts`. Nothing starts R.
    fn native_r(prompts: &Prompts) -> Backend {
        Backend::NativeR(
            NativeR::new(
                PathBuf::from("app"),
                3838,
                Duration::from_secs(180),
                RDiscovery::system(),
            )
            .with_prompts(prompts.clone()),
        )
    }

    /// The three actions that answer a prompt.
    fn prompt_actions() -> [LifecycleAction; 3] {
        [
            LifecycleAction::Install {
                lib_path: Some("app-local".into()),
            },
            LifecycleAction::SkipInstall,
            LifecycleAction::SelectRuntime {
                runtime_path: Some("/r".into()),
            },
        ]
    }

    fn select_app(id: &str) -> LifecycleAction {
        LifecycleAction::SelectApp {
            app_id: Some(id.to_string()),
        }
    }

    /// A suite of one shinylive app, `a`, in `resources`, with no pick.
    /// Nothing starts.
    fn suite_in(resources: &Path) -> Arc<Suite> {
        let manifest = parse_apps_manifest(
            &json!({
                "schema_version": "2",
                "apps": [{
                    "id": "a",
                    "name": "A",
                    "runtime_strategy": "shinylive",
                    "serve": {"kind": "shinylive", "subdir": "a"}
                }]
            })
            .to_string(),
            resources,
            "apps-manifest.json",
        )
        .expect("a valid manifest");
        let config = serde_json::from_value(json!({
            "app_name": "Suite",
            "app_slug": "suite",
            "backend": "shinylive"
        }))
        .expect("the suite's settings");
        Suite::new(SuiteParts {
            manifest,
            config,
            resources: resources.to_path_buf(),
            home: resources.join("home"),
            log: StatusLog::new(),
            nav: Arc::new(Mutex::new(NavPolicy::new(
                app::shell_urls(true, false),
                true,
            ))),
            presets: Presets::new(Vec::new()),
            discoveries: Discoveries::system(),
            runtime: tokio::runtime::Handle::current(),
            lines: None,
            instance: None,
        })
    }

    #[test]
    fn route_sends_prompt_actions_to_the_backend() {
        let p = Prompts::new(vec![]);
        let b = native_r(&p);
        let _answer = p.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
        assert_eq!(
            route(Runner::Single(&b), &LifecycleAction::SkipInstall),
            Routed::Answer(Delivery::Delivered)
        );
        assert_eq!(b.pending(), None);

        // The runtime picker does not take a button of the install prompt.
        let _picker = p.ask(PromptKind::Runtime, 2, Phase::RuntimeVersionsFound);
        assert_eq!(
            route(Runner::Single(&b), &LifecycleAction::SkipInstall),
            Routed::Answer(Delivery::OtherKind)
        );
        assert_eq!(b.pending(), Some((PromptKind::Runtime, 2)));
    }

    #[test]
    fn route_without_a_prompt() {
        let site = tempfile::tempdir().expect("a temporary folder");
        let native = native_r(&Prompts::new(vec![]));
        let shinylive = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
        for runner in [
            Runner::Single(&native),
            Runner::Single(&shinylive),
            Runner::Refused,
        ] {
            for action in prompt_actions() {
                assert_eq!(
                    route(runner, &action),
                    Routed::Answer(Delivery::NoPrompt),
                    "{action:?}"
                );
            }
        }
    }

    /// A single app logs `select_app` and `back_to_launcher` and
    /// drops them.
    #[test]
    fn suite_actions_are_ignored_in_a_single_app() {
        let b = native_r(&Prompts::new(vec![]));
        for action in [select_app("a"), LifecycleAction::BackToLauncher] {
            assert_eq!(
                route(Runner::Single(&b), &action),
                Routed::SuitesOnly,
                "{action:?}"
            );
        }
        assert_eq!(
            routed_line("back_to_launcher", Routed::SuitesOnly).as_deref(),
            Some("lifecycle action back_to_launcher applies to suites only; ignored")
        );
        assert_eq!(
            route(Runner::Single(&b), &LifecycleAction::Retry),
            Routed::Retry
        );
        assert_eq!(
            route(Runner::Single(&b), &LifecycleAction::Quit),
            Routed::Quit
        );
    }

    /// After a refusal there is no suite to pick from or go back to,
    /// and Retry keeps its plain path.
    #[test]
    fn after_a_refusal_no_suite_action_runs() {
        assert_eq!(route(Runner::Refused, &select_app("a")), Routed::NoSuite);
        assert_eq!(
            route(Runner::Refused, &LifecycleAction::BackToLauncher),
            Routed::NoSuite
        );
        assert_eq!(
            route(Runner::Refused, &LifecycleAction::Retry),
            Routed::Retry
        );
        assert_eq!(route(Runner::Refused, &LifecycleAction::Quit), Routed::Quit);
        assert_eq!(
            routed_line("select_app", Routed::NoSuite).as_deref(),
            Some("lifecycle action select_app: no suite is running; ignored")
        );
    }

    /// Retry after a refusal takes the plain path, which with no backend
    /// shows the lifecycle page and pushes the settings error again, never
    /// the launcher. `retry` itself takes a `Webview`, which a unit test
    /// cannot make, so the screen is checked by hand.
    #[test]
    fn retry_after_a_refusal_shows_the_error_again() {
        assert_eq!(
            route(Runner::Refused, &LifecycleAction::Retry),
            Routed::Retry
        );
        assert_eq!(app::first_page(false), LIFECYCLE_PAGE);
    }

    /// A suite's controller takes the picks, Back and
    /// Retry; its current pick's backend takes the prompt answers.
    #[tokio::test]
    async fn suite_actions_go_to_the_suite() {
        let resources = tempfile::tempdir().expect("a temporary folder");
        let suite = suite_in(resources.path());
        for action in [
            select_app("a"),
            LifecycleAction::BackToLauncher,
            LifecycleAction::Retry,
        ] {
            assert_eq!(
                route(Runner::Suite(&suite), &action),
                Routed::Suite,
                "{action:?}"
            );
        }
        for action in prompt_actions() {
            assert_eq!(
                route(Runner::Suite(&suite), &action),
                Routed::Answer(Delivery::NoPrompt),
                "{action:?}"
            );
        }
        assert_eq!(
            routed_line("install", Routed::Answer(Delivery::NoPrompt)).as_deref(),
            Some("lifecycle_action install: no prompt is waiting; ignored")
        );
        assert_eq!(
            route(Runner::Suite(&suite), &LifecycleAction::Quit),
            Routed::Quit
        );
        assert_eq!(suite.current(), None);
    }

    #[test]
    fn the_launcher_is_its_own_sender() {
        for windows in [false, true] {
            let launcher = shell_page_url(LAUNCHER_PAGE, windows);
            assert_eq!(sender_of(&launcher, windows), Sender::Launcher);
            let mut marked = launcher.clone();
            marked.set_query(Some("x=1"));
            marked.set_fragment(Some("y"));
            assert_eq!(sender_of(&marked, windows), Sender::Launcher);
            assert_eq!(
                sender_of(&shell_page_url(LIFECYCLE_PAGE, windows), windows),
                Sender::OtherPage
            );
        }
    }

    /// The INFO line for each action that changes nothing: an answer no
    /// prompt took, a suite action in a single app or after
    /// a refusal.
    #[test]
    fn routed_lines_name_the_action() {
        assert_eq!(
            routed_line("skip_install", Routed::Answer(Delivery::NoPrompt)).as_deref(),
            Some("lifecycle_action skip_install: no prompt is waiting; ignored")
        );
        assert_eq!(
            routed_line("install", Routed::Answer(Delivery::OtherKind)).as_deref(),
            Some("lifecycle_action install: the prompt waiting is for another step; ignored")
        );
        assert_eq!(
            routed_line("select_app", Routed::SuitesOnly).as_deref(),
            Some("lifecycle action select_app applies to suites only; ignored")
        );
        assert_eq!(
            routed_line("back_to_launcher", Routed::NoSuite).as_deref(),
            Some("lifecycle action back_to_launcher: no suite is running; ignored")
        );
        for routed in [
            Routed::Answer(Delivery::Delivered),
            Routed::Retry,
            Routed::Quit,
            Routed::Suite,
        ] {
            assert_eq!(routed_line("x", routed), None, "{routed:?}");
        }
    }

    #[test]
    fn ipc_line_names_the_reply() {
        let b = Batch {
            seq: 3,
            items: vec![
                Status::new(Phase::FindingRuntime, "Looking for R..."),
                Status::bare(Phase::Error),
            ],
        };
        assert_eq!(
            ipc_line(
                None,
                &b,
                Duration::from_millis(1234),
                "tauri://localhost/lifecycle.html"
            ),
            "ipc lifecycle_next after=null seq=3 items=2 waited=1234ms phases=finding_runtime,error from tauri://localhost/lifecycle.html"
        );
        let empty = Batch {
            seq: 3,
            items: vec![],
        };
        assert_eq!(
            ipc_line(
                Some(3),
                &empty,
                Duration::from_millis(25000),
                "tauri://localhost/lifecycle.html"
            ),
            "ipc lifecycle_next after=3 seq=3 items=0 waited=25000ms phases= from tauri://localhost/lifecycle.html"
        );
    }

    #[test]
    fn refusals_say_not_allowed() {
        assert_eq!(NOT_ALLOWED, "not allowed");
    }

    /// A refused sender is named, its address cut.
    #[test]
    fn refused_senders_are_named() {
        let app = Url::parse("http://127.0.0.1:3838/").unwrap();
        assert_eq!(
            ignored_line(Some(&app)),
            "Ignored a control action from http://127.0.0.1:3838/"
        );
        assert_eq!(
            ignored_line(None),
            "Ignored a control action from an unknown page"
        );
        let long = format!("http://127.0.0.1:3838/{}", "p".repeat(278));
        let long = Url::parse(&long).unwrap();
        assert_eq!(long.as_str().chars().count(), 300);
        assert_eq!(
            ignored_line(Some(&long)),
            format!(
                "Ignored a control action from {}... (cut from 300 characters)",
                &long.as_str()[..200]
            )
        );
    }

    /// The readings go to the usage window's own page, and to no
    /// other page or window.
    #[test]
    fn only_the_usage_page_may_ask_for_readings() {
        for windows in [false, true] {
            let usage = shell_page_url("usage.html", windows);
            assert!(may_read_usage("usage", &usage, windows));
            assert!(!may_read_usage("main", &usage, windows));
            let lifecycle = shell_page_url(LIFECYCLE_PAGE, windows);
            let elsewhere = Url::parse("http://127.0.0.1:3838/usage.html").unwrap();
            for other in [
                &lifecycle,
                &elsewhere,
                &shell_page_url("usage.html", !windows),
            ] {
                assert!(!may_read_usage("usage", other, windows), "{other}");
            }
        }
        // Nor may the usage page act as a shell page.
        let usage = shell_page_url("usage.html", false);
        for suite in [false, true] {
            let shells = app::shell_urls(suite, false);
            assert!(!is_trusted_sender("usage", &usage, &shells));
            assert!(!is_trusted_sender("main", &usage, &shells));
        }
    }

    /// The shell page's last call, made while the window moves on
    /// to the app page, is refused with the debug line only; every other
    /// refusal is a WARN.
    #[test]
    fn the_shell_page_being_left_is_refused_quietly() {
        let shells = app::shell_urls(true, false);
        let lifecycle = shell_page_url(LIFECYCLE_PAGE, false);
        let with_query = Url::parse(&format!("{lifecycle}?app=native")).unwrap();
        let launcher = shell_page_url(LAUNCHER_PAGE, false);
        let app_page = Url::parse("http://127.0.0.1:3838/").unwrap();
        for page in [&lifecycle, &with_query, &launcher] {
            assert_eq!(
                refusal_level("main", Some(&app_page), Some(page), &shells),
                Level::Debug,
                "{page}"
            );
        }
        // The app page has committed, so the old page is gone.
        assert_eq!(
            refusal_level("main", Some(&app_page), Some(&app_page), &shells),
            Level::Warn
        );
        // The wrapper has left the committed page, or none has committed.
        assert_eq!(
            refusal_level("main", Some(&app_page), None, &shells),
            Level::Warn
        );
        // The window's address cannot be read.
        assert_eq!(
            refusal_level("main", None, Some(&lifecycle), &shells),
            Level::Warn
        );
        // Another window.
        assert_eq!(
            refusal_level("usage", Some(&app_page), Some(&lifecycle), &shells),
            Level::Warn
        );
        // Windows addresses the shell pages over http://tauri.localhost.
        let windows = app::shell_urls(false, true);
        let windows_page = shell_page_url(LIFECYCLE_PAGE, true);
        assert_eq!(
            refusal_level("main", Some(&app_page), Some(&windows_page), &windows),
            Level::Debug
        );
        assert_eq!(
            refusal_level("main", Some(&app_page), Some(&lifecycle), &windows),
            Level::Warn
        );
    }

    /// The lines for a failed action.
    #[test]
    fn action_failure_lines() {
        assert_eq!(action_failed_line("x"), "IPC action failed: x");
    }

    /// A pick or Back leaves the crashed app behind, so its address goes;
    /// Retry and Quit keep it.
    #[test]
    fn picks_and_back_forget_the_crashed_address() {
        assert!(forgets_crashed_address(&select_app("a")));
        assert!(forgets_crashed_address(&LifecycleAction::BackToLauncher));
        assert!(!forgets_crashed_address(&LifecycleAction::Retry));
        assert!(!forgets_crashed_address(&LifecycleAction::Quit));
    }
}
