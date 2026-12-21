//! The main window's size and place between runs: the
//! wrapper's own file in upstream's shape, upstream's test for a place that
//! is still on a screen, and the save that waits until the window is still.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, io, slice};

use serde::{Deserialize, Serialize};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::config::WindowSize;
use crate::debug;
use crate::preferences::{app_dir, write_replacing};
use crate::process::lock;

/// The state file's name in the app's folder.
const STATE_FILE: &str = "window-state.json";

/// The widths and heights a saved state may have, in logical pixels: from
/// the smallest the R side allows to more than any screen has.
const SIZES: std::ops::RangeInclusive<f64> = 100.0..=100_000.0;

/// How long after the last move or resize the state is saved.
pub const SAVE_AFTER: Duration = Duration::from_millis(400);

/// What a run leaves for the next: the window's outer position in physical
/// pixels, its inner size in logical pixels, and whether it was maximized.
/// While it is maximized the position and size stay the ones it had before.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(into = "StateFile", try_from = "StateFile")]
pub struct State {
    pub x: i32,
    pub y: i32,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

/// [`State`] as the file has it, which is upstream's shape.
#[derive(Serialize, Deserialize)]
struct StateFile {
    bounds: Bounds,
    #[serde(rename = "isMaximized")]
    is_maximized: bool,
}

#[derive(Serialize, Deserialize)]
struct Bounds {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
}

impl From<State> for StateFile {
    fn from(state: State) -> Self {
        StateFile {
            bounds: Bounds {
                x: state.x,
                y: state.y,
                width: state.width,
                height: state.height,
            },
            is_maximized: state.maximized,
        }
    }
}

impl TryFrom<StateFile> for State {
    type Error = &'static str;

    fn try_from(file: StateFile) -> Result<Self, Self::Error> {
        let Bounds {
            x,
            y,
            width,
            height,
        } = file.bounds;
        if !(SIZES.contains(&width) && SIZES.contains(&height)) {
            return Err("a width or height no window has");
        }
        Ok(State {
            x,
            y,
            width,
            height,
            maximized: file.is_maximized,
        })
    }
}

/// `<home>/.shinytauri/apps/<slug>/window-state.json`, beside the app's
/// preferences.
pub fn path(home: &Path, slug: &str) -> PathBuf {
    app_dir(home, slug).join(STATE_FILE)
}

/// The state in `path`; `None` for a file that is missing, cannot be read,
/// or holds a wrong type or a size no window has.
pub fn load(path: &Path) -> Option<State> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Writes `state` to `path` as the preferences are written.
pub fn save(path: &Path, state: &State) -> io::Result<()> {
    write_replacing(path, &serde_json::to_vec(state)?)
}

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Whether `saved` overlaps one of `work_areas` by at least one pixel each
/// way, as upstream tests it.
pub fn on_screen(saved: &Rect, work_areas: &[Rect]) -> bool {
    // In `i64`, as a file may hold a position at the end of `i32`'s range.
    let overlap = |a: i32, a_len: i32, b: i32, b_len: i32| {
        let (a, a_len) = (i64::from(a), i64::from(a_len));
        let (b, b_len) = (i64::from(b), i64::from(b_len));
        a < b + b_len && a + a_len > b
    };
    work_areas.iter().any(|area| {
        overlap(saved.x, saved.width, area.x, area.width)
            && overlap(saved.y, saved.height, area.y, area.height)
    })
}

/// How the main window opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The inner size, in logical pixels.
    pub width: f64,
    pub height: f64,
    /// The outer position, in physical pixels; `None` centers the window.
    pub position: Option<(i32, i32)>,
    /// The scale factor of the screen `position` is on, 1 without one:
    /// macOS places windows in logical pixels.
    pub scale: f64,
    pub maximized: bool,
    /// The debug line that says which of the three cases this is.
    pub line: &'static str,
}

/// Where the window opens, given the `saved` state, the settings' size and
/// each monitor's work area and scale factor. The saved size, scaled
/// by the monitor's factor, must overlap its work area; the size is used
/// also when the position is not.
pub fn placement(
    saved: Option<&State>,
    default: &WindowSize,
    monitors: &[(Rect, f64)],
) -> Placement {
    let Some(saved) = saved else {
        return Placement {
            width: default.width,
            height: default.height,
            position: None,
            scale: 1.0,
            maximized: false,
            line: "window state: none",
        };
    };
    let scale = monitors.iter().find_map(|(area, scale)| {
        let rect = Rect {
            x: saved.x,
            y: saved.y,
            width: (saved.width * scale).round() as i32,
            height: (saved.height * scale).round() as i32,
        };
        on_screen(&rect, slice::from_ref(area)).then_some(*scale)
    });
    Placement {
        width: saved.width,
        height: saved.height,
        position: scale.map(|_| (saved.x, saved.y)),
        scale: scale.unwrap_or(1.0),
        maximized: saved.maximized,
        line: match scale {
            Some(_) => "window state: restored",
            None => "window state: off screen",
        },
    }
}

/// The main window as an event found it, in [`State`]'s units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed {
    pub x: i32,
    pub y: i32,
    pub width: f64,
    pub height: f64,
    pub minimized: bool,
    pub maximized: bool,
}

/// What to save for `now` after `prev` was saved: nothing while
/// minimized, and while maximized `prev`'s bounds, so that the next run's
/// window has a normal size to go back to. Without a `prev` those are the
/// maximized window's, as upstream's are.
pub fn next_state(prev: Option<&State>, now: &Observed) -> Option<State> {
    if now.minimized {
        return None;
    }
    let seen = State {
        x: now.x,
        y: now.y,
        width: now.width,
        height: now.height,
        maximized: now.maximized,
    };
    match prev {
        Some(prev) if now.maximized => Some(State {
            maximized: true,
            ..*prev
        }),
        _ => Some(seen),
    }
}

/// Saves the main window's state [`SAVE_AFTER`] its last move or resize. It
/// only writes what it is given and never reads a window, so a flush at the
/// exit needs none.
pub struct Saver {
    path: PathBuf,
    rt: Handle,
    /// What the last event found, until it is written.
    pending: Mutex<Pending>,
    /// The state last written, or the one the run started from. Held while
    /// writing, so one write runs at a time and a flush waits for it;
    /// `pending` is not, so an event never waits for the disk.
    written: Mutex<Option<State>>,
}

#[derive(Default)]
struct Pending {
    now: Option<Observed>,
    timer: Option<JoinHandle<()>>,
}

impl Saver {
    /// A saver for the file `path`, whose state at the start was `prev`,
    /// with its timer on `rt`.
    pub fn new(path: PathBuf, prev: Option<State>, rt: Handle) -> Arc<Saver> {
        Arc::new(Saver {
            path,
            rt,
            pending: Mutex::default(),
            written: Mutex::new(prev),
        })
    }

    /// Keeps `now` as the state to save and starts the wait again.
    pub fn touch(self: &Arc<Self>, now: Observed) {
        let saver = Arc::clone(self);
        let timer = self.rt.spawn(async move {
            tokio::time::sleep(SAVE_AFTER).await;
            saver.flush();
        });
        let mut pending = lock(&self.pending);
        pending.now = Some(now);
        if let Some(earlier) = pending.timer.replace(timer) {
            earlier.abort();
        }
    }

    /// Writes the state that waits, if one does. A failed write is a debug
    /// line only.
    pub fn flush(&self) {
        let mut written = lock(&self.written);
        let Some(now) = lock(&self.pending).now.take() else {
            return;
        };
        let Some(state) = next_state(written.as_ref(), &now) else {
            return;
        };
        match save(&self.path, &state) {
            Ok(()) => *written = Some(state),
            Err(e) => debug::debug(&format!(
                "Could not save the window state {}: {e}",
                self.path.display()
            )),
        }
    }
}

#[cfg(test)]
#[path = "unit_tests/window_state.rs"]
mod tests;
