use super::*;

use crate::backend::Backend;
use crate::config::ShellConfig;
use crate::r_launch::R_COMMAND_LIMIT;

/// An interrupted install's WARN keeps the first line of
/// its message, escaped, and none of R's lines after it.
#[test]
fn an_interrupted_install_line_keeps_r_out() {
    assert_eq!(
        interrupted_install_line("Failed to install a:\ntrying URL 'https://u:t@repo/a'"),
        "An R package install that a stop interrupted failed: Failed to install a:"
    );
    assert_eq!(
        interrupted_install_line("Could not install a: \u{1b}[31mno"),
        "An R package install that a stop interrupted failed: Could not install a: \\u{1b}[31mno"
    );
}

/// A bundled or downloaded R runs without `R_ENVIRON` and
/// `R_PROFILE`, in the app's folder; a system R keeps the inherited
/// environment and folder; none runs with `--vanilla`.
#[test]
fn r_child_by_source() {
    let (rscript, work) = (OsStr::new("/r/Rscript"), Path::new("/w"));
    for source in [RuntimeSource::Bundled, RuntimeSource::Downloaded] {
        let spec = r_child(rscript, source, work);
        assert_eq!(spec.program, rscript, "{source:?}");
        assert_eq!(spec.env_value("R_ENVIRON"), Some(None), "{source:?}");
        assert_eq!(spec.env_value("R_PROFILE"), Some(None), "{source:?}");
        assert_eq!(spec.env.len(), 2, "{source:?}");
        assert_eq!(spec.cwd.as_deref(), Some(work), "{source:?}");
        assert!(spec.args.is_empty(), "{source:?}");
    }
    // No changes at all: the inherited environment and folder.
    assert_eq!(
        r_child(rscript, RuntimeSource::System, work),
        ChildSpec::new(rscript)
    );
}

/// A bundled R lives inside the app's AppImage and keeps the environment
/// its `AppRun` set; a downloaded or system R gets the user's own search
/// paths back.
#[test]
fn a_bundled_runtime_keeps_the_image_environment() {
    let (rscript, work) = (OsStr::new("/r/Rscript"), Path::new("/w"));
    let image = |name: &str| match name {
        "APPDIR" => Some(OsString::from("/tmp/.mount_abc")),
        "LD_LIBRARY_PATH" => Some(OsString::from("/tmp/.mount_abc/usr/lib/:/opt/mine:")),
        _ => None,
    };
    let bundled = r_child(rscript, RuntimeSource::Bundled, work);
    assert!(bundled.keep_image_env);
    let probe = bundled.arg("-e").arg(VERSION_PROBE);
    assert_eq!(probe.env_on(Os::Linux, image), probe.env);
    let scrubbed = (
        OsString::from("LD_LIBRARY_PATH"),
        Some(OsString::from("/opt/mine")),
    );
    for source in [RuntimeSource::Downloaded, RuntimeSource::System] {
        let spec = r_child(rscript, source, work);
        assert!(!spec.keep_image_env, "{source:?}");
        let env = spec.env_on(Os::Linux, image);
        assert_eq!(env.last(), Some(&scrubbed), "{source:?}");
    }
}

#[test]
fn launch_libraries_put_the_bundled_one_first() {
    let (bundled, user) = (Path::new("/res/runtime/R/library"), Path::new("/u/lib"));
    assert!(launch_lib_paths(None, None).is_empty());
    assert_eq!(
        launch_lib_paths(Some(bundled), None),
        ["/res/runtime/R/library"]
    );
    assert_eq!(launch_lib_paths(None, Some(user)), ["/u/lib"]);
    assert_eq!(
        launch_lib_paths(Some(bundled), Some(user)),
        ["/res/runtime/R/library", "/u/lib"]
    );
}

#[test]
fn the_system_discovery_uses_the_plain_command() {
    let discovery = RDiscovery::system();
    assert_eq!(discovery.os, Os::current());
    assert_eq!(discovery.command, rscript_command(Os::current()));
    assert_eq!(discovery.roots, SearchRoots::system());
}

fn backend(app_dir: &str) -> NativeR {
    NativeR::new(
        PathBuf::from(app_dir),
        3838,
        Duration::from_secs(180),
        RDiscovery::system(),
    )
}

#[test]
fn a_new_backend_uses_the_r_command_limit() {
    let r = backend("app");
    assert_eq!(r.core.limits.command, R_COMMAND_LIMIT);
    let r = r.with_command_limit(Duration::from_secs(1));
    assert_eq!(r.core.limits.command, Duration::from_secs(1));
    assert!(!r.is_running());
    assert_eq!(r.current_pid(), None);
}

/// A backend made without `with_home` keeps its files beside the app,
/// never under the user's home.
#[test]
fn the_folders_default_to_the_app_folders_parent() {
    let r = backend("/res/app");
    assert_eq!(r.core.resources, Path::new("/res"));
    assert_eq!(r.core.home, Path::new("/res"));
    assert_eq!(r.core.temp, std::env::temp_dir());
    assert_eq!(r.core.settings, Settings::default());
    assert_eq!(r.core.limits, Limits::default());
    assert_eq!(r.os_release, Path::new("/etc/os-release"));
}

#[test]
fn the_builders_replace_each_part() {
    let settings = Settings {
        auto_download: true,
        ..Settings::default()
    };
    let limits = Limits {
        pip: Duration::from_secs(1),
        ..Limits::default()
    };
    let r = backend("/res/app")
        .with_resources(PathBuf::from("/other"))
        .with_home(PathBuf::from("/home/u"))
        .with_settings(settings.clone())
        .with_limits(limits.clone())
        .with_os_release(PathBuf::from("/tmp/os-release"))
        .with_temp_dir(PathBuf::from("/t"));
    assert_eq!(r.app_dir, Path::new("/res/app"));
    assert_eq!(r.core.resources, Path::new("/other"));
    assert_eq!(r.core.home, Path::new("/home/u"));
    assert_eq!(r.core.temp, Path::new("/t"));
    assert_eq!(r.core.settings, settings);
    assert_eq!(r.core.limits, limits);
    assert_eq!(r.os_release, Path::new("/tmp/os-release"));
}

/// A failed check counts each cleaned name once.
#[test]
fn every_package_is_cleaned_once() {
    let packages = ["shiny", "bs;lib", "shiny", ";;", "data.table"].map(String::from);
    assert_eq!(every_package(&packages), ["shiny", "bslib", "data.table"]);
    assert!(every_package(&[]).is_empty());
}

/// An install's events as the start shows them.
#[test]
fn install_events_become_statuses() {
    assert_eq!(
        install_status(InstallEvent::Waiting),
        Status::new(
            Phase::CheckingPackages,
            "Waiting for another install into this library to finish..."
        )
    );
    let installing = InstallEvent::Installing {
        package: "rematch".to_owned(),
        index: 1,
        total: 2,
    };
    assert_eq!(
        install_status(installing),
        Status::new(Phase::InstallingPackages, "Installing rematch...")
            .with_detail(json!({"index": 1, "total": 2}))
    );
}

#[test]
fn library_choices_as_r_text() {
    let folder_choice = LibTarget::Folder(PathBuf::from("/h/R libs"));
    assert_eq!(lib_text(&folder_choice).as_deref(), Some("/h/R libs"));
    assert_eq!(lib_text(&LibTarget::System), None);
}

#[test]
fn answers_reach_the_prompt() {
    let prompts = Prompts::new(Vec::new());
    let r = backend("app").with_prompts(prompts.clone());
    assert_eq!(r.pending(), None);
    let _answer = prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(r.pending(), Some((PromptKind::Install, 1)));
    assert_eq!(
        r.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::Delivered
    );
    assert_eq!(r.pending(), None);
    assert_eq!(
        r.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::NoPrompt
    );
}

#[test]
fn backend_new_passes_the_folders_settings_and_answers() {
    let cfg: ShellConfig = serde_json::from_value(json!({
        "app_name": "My App",
        "app_slug": "my-app",
        "backend": "native-r",
        "backend_config": {"runtime_strategy": "auto-download", "app_slug": "my-app"},
        "shutdown_timeout": 4000
    }))
    .expect("a settings file");
    let backend = Backend::new(&cfg, Path::new("/res"), Path::new("/home/u"))
        .with_answers(vec![LifecycleAction::SkipInstall]);
    let Backend::NativeR(r) = backend else {
        panic!("not the native R backend");
    };
    assert_eq!(r.app_dir, Path::new("/res/app"));
    assert_eq!(r.core.resources, Path::new("/res"));
    assert_eq!(r.core.home, Path::new("/home/u"));
    assert_eq!(r.core.settings, Settings::from_config(&cfg));
    let mut answer = r
        .core
        .prompts
        .ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(
        answer.try_recv().map(|a| a.action),
        Ok(LifecycleAction::SkipInstall)
    );
}
