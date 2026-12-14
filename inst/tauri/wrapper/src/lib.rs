pub mod about;
pub mod app;
pub mod apps_manifest;
pub mod backend;
pub mod bioc;
pub mod commands;
pub mod config;
pub mod container;
pub mod crash;
pub mod debug;
pub mod download;
pub mod engine;
#[cfg(target_os = "linux")]
pub mod frames_linux;
#[cfg(target_os = "macos")]
pub mod frames_macos;
pub mod instance;
pub mod lines;
pub mod logfile;
pub mod manifest;
pub mod menus;
pub mod permissions;
pub mod ports;
pub mod preferences;
pub mod process;
pub mod prompt;
pub mod py_launch;
pub mod quit;
pub mod r_install;
pub mod r_launch;
pub mod readiness;
pub mod relay;
pub mod runtime_manifest;
pub mod runtimes;
pub mod session;
pub mod shell;
pub mod static_server;
pub mod status;
pub mod suite;
pub mod tray;
pub mod updater;
pub mod updates;
pub mod urls;
pub mod usage;
pub mod usage_procs;
pub mod usage_window;
pub mod versions;
pub mod wasm_compiler;
pub mod web_downloads;
pub mod webdata;
pub mod window_state;

/// Start the wrapper app.
pub fn run() {
    app::run();
}
