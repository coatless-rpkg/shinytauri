//! The `shinylive` backend: the wrapper serves the exported site itself. There
//! is no runtime to find and no readiness probe: the server is ready once it
//! is bound.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::json;

use super::StartError;
use crate::static_server::{RootIndex, StaticServer, serve_dir};
use crate::status::{Phase, Status, StatusLog};

/// Serves a shinylive site from a folder.
pub struct Shinylive {
    site: PathBuf,
    /// Whether the site's root must hold `index.html`.
    root_index: RootIndex,
    /// Starts and stops take turns, so a stop always finds the server that a
    /// start bound, and its statuses follow the start's.
    turn: tokio::sync::Mutex<()>,
    /// The bound server.
    server: Mutex<Option<StaticServer>>,
}

impl Shinylive {
    /// A backend for a single app's site in `site`, which must hold
    /// `index.html`. A suite's site, which has none at its root, takes
    /// [`Shinylive::suite_site`].
    pub fn new(site: PathBuf) -> Shinylive {
        Shinylive::serving(site, RootIndex::Required)
    }

    /// A backend for a suite's `shinylive-site` in `site`, whose root holds
    /// a folder per app, `shinylive/` and `shinylive-sw.js`, and no
    /// `index.html`. An app's own `index.html` is checked when the
    /// app is picked.
    pub fn suite_site(site: PathBuf) -> Shinylive {
        Shinylive::serving(site, RootIndex::NotRequired)
    }

    fn serving(site: PathBuf, root_index: RootIndex) -> Shinylive {
        Shinylive {
            site,
            root_index,
            turn: tokio::sync::Mutex::new(()),
            server: Mutex::new(None),
        }
    }

    /// Whether the server is bound.
    pub fn is_running(&self) -> bool {
        self.server().is_some()
    }

    /// The bound server's port, while one is bound.
    pub fn port(&self) -> Option<u16> {
        self.server().as_ref().map(|server| server.port)
    }

    /// Serves the site on a port the OS picks, and gives the port. A failure
    /// is reported as `error` with the reason in `detail.error`.
    pub async fn start(&self, log: Arc<StatusLog>) -> Result<u16, StartError> {
        let _turn = self.turn.lock().await;
        log.push(Status::new(Phase::StartingServer, "Starting server..."));
        match serve_dir(&self.site, self.root_index).await {
            Ok(server) => {
                let port = server.port;
                // A server that an earlier start left is dropped, which
                // stops it.
                *self.server() = Some(server);
                log.push(Status::new(Phase::ServerReady, "Server ready"));
                Ok(port)
            }
            Err(err) => {
                let message = err.to_string();
                log.push(
                    Status::new(Phase::Error, message.clone())
                        .with_detail(json!({ "error": message })),
                );
                Err(StartError::Reported)
            }
        }
    }

    /// Stops the server, if one is bound, and waits until its port is free.
    pub async fn stop(&self, log: &Arc<StatusLog>) {
        let _turn = self.turn.lock().await;
        log.push(Status::new(Phase::StoppingServer, "Stopping server..."));
        let server = self.server().take();
        if let Some(server) = server {
            server.close().await;
        }
        log.push(Status::bare(Phase::AppExit));
    }

    fn server(&self) -> MutexGuard<'_, Option<StaticServer>> {
        self.server.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
