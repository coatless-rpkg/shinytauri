//! The console relay's rules: the page's console errors and warnings, and its
//! uncaught errors and rejections, as ERROR `[renderer]` lines in the log,
//! and what R or Python writes under shinylive ([`OUTPUT`]) as INFO ones,
//! with control characters escaped, cut at [`MESSAGE_MAX`] characters, and
//! capped per page load and per run. Also the line for a page that failed to
//! load. No Tauri types: `shell.rs` connects each system's source to a
//! [`Relay`]. On macOS and Linux [`RELAY_JS`] posts each message to a script
//! message handler of the wrapper's own; on Windows WebView2's DevTools
//! protocol reports them. Neither is Tauri IPC: the page reaches no command.
//! On Linux wry hands the posts to Tauri's IPC as well, which refuses them and
//! answers each with one `console.error` in the page, which the script does
//! not relay.

use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::debug::{self, Level};
use crate::logfile::{cut, escape_controls};
use crate::process::lock;
use crate::urls::shorten_for_log;

/// The page script, added to the main frame on macOS and Linux.
pub const RELAY_JS: &str = include_str!("relay.js");
/// The most lines one page load writes.
pub const PAGE_CAP: u32 = 100;
/// The most lines one run writes.
pub const RUN_CAP: u32 = 1000;
/// The most characters of a message a line keeps.
pub const MESSAGE_MAX: usize = 2000;
/// The name of the wrapper's script message handler.
pub const HANDLER: &str = "shinytauriConsole";
/// How shinylive starts the `console.error` for each line that R or Python
/// writes to its error output. R's messages go there too, such as "Loading
/// required package: shiny".
pub const OUTPUT: &str = "preload error:";
/// The WARN once a cap is reached.
pub const CAPPED: &str = "[renderer] Further console messages are not logged";
/// A failed WebView2 load's description.
pub const WEBVIEW2_DESCRIPTION: &str = "WebView2 error status";

/// What the page sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayLevel {
    /// `console.error`.
    Error,
    /// `console.warn`.
    Warn,
    /// An uncaught error.
    Exception,
    /// An unhandled promise rejection.
    Rejection,
}

impl RelayLevel {
    /// The level a page script's `level` word names.
    fn from_word(word: &str) -> Option<RelayLevel> {
        match word {
            "error" => Some(RelayLevel::Error),
            "warn" => Some(RelayLevel::Warn),
            "exception" => Some(RelayLevel::Exception),
            "rejection" => Some(RelayLevel::Rejection),
            _ => None,
        }
    }
}

/// One message the relay accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayMessage {
    pub level: RelayLevel,
    pub message: String,
}

/// The page script's post: a JSON object with exactly two members, a
/// `level` word and a string `message`; anything else is `None`.
pub fn parse_message(json: &str) -> Option<RelayMessage> {
    let Ok(Value::Object(members)) = serde_json::from_str(json) else {
        return None;
    };
    if members.len() != 2 {
        return None;
    }
    let level = RelayLevel::from_word(members.get("level")?.as_str()?)?;
    let message = members.get("message")?.as_str()?.to_owned();
    Some(RelayMessage { level, message })
}

/// WebView2's `Runtime.consoleAPICalled` parameters: `error` and `warning`
/// calls only, each argument read as the page's console would show it, joined
/// by one space.
pub fn from_console_api_called(params: &str) -> Option<RelayMessage> {
    let params: Value = serde_json::from_str(params).ok()?;
    let level = match params.get("type")?.as_str()? {
        "error" => RelayLevel::Error,
        "warning" => RelayLevel::Warn,
        _ => return None,
    };
    let args = params.get("args")?.as_array()?;
    let message = args.iter().map(argument_text).collect::<Vec<_>>().join(" ");
    Some(RelayMessage { level, message })
}

/// A `Runtime.RemoteObject` as text: its `value` when that
/// is a string, else its `description`, else its `value` as JSON, else its
/// `type`.
fn argument_text(arg: &Value) -> String {
    if let Some(text) = arg.get("value").and_then(Value::as_str) {
        return text.to_owned();
    }
    if let Some(text) = arg.get("description").and_then(Value::as_str) {
        return text.to_owned();
    }
    if let Some(value) = arg.get("value") {
        return value.to_string();
    }
    arg.get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// WebView2's `Runtime.exceptionThrown` parameters: the exception's
/// `description`, else the details' `text`.
pub fn from_exception_thrown(params: &str) -> Option<RelayMessage> {
    let params: Value = serde_json::from_str(params).ok()?;
    let details = params.get("exceptionDetails")?;
    let message = details
        .get("exception")
        .and_then(|exception| exception.get("description"))
        .and_then(Value::as_str)
        .or_else(|| details.get("text").and_then(Value::as_str))?;
    Some(RelayMessage {
        level: RelayLevel::Exception,
        message: message.to_owned(),
    })
}

/// The level and the line for `m`: the message cut, then escaped to one line.
/// A line of R's or Python's output is INFO and goes without [`OUTPUT`].
pub fn relay_line(m: &RelayMessage) -> (Level, String) {
    let (level, text) = match m.message.strip_prefix(OUTPUT) {
        Some(output) if m.level == RelayLevel::Error => (Level::Info, output),
        _ => (Level::Error, m.message.as_str()),
    };
    let line = format!("[renderer] {}", escape_controls(&cut(text, MESSAGE_MAX)));
    (level, line)
}

/// The ERROR line for a page that failed to load.
pub fn load_failure_line(url: &str, description: &str, code: i64) -> String {
    format!(
        "[renderer] failed to load {}: {} ({code})",
        escape_controls(&shorten_for_log(url)),
        escape_controls(description)
    )
}

/// What the caps do with the next message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admit {
    /// Write its line.
    Write,
    /// A cap has just been reached: write [`CAPPED`] instead.
    WarnThenDrop,
    /// Write nothing.
    Drop,
}

/// The caps: [`PAGE_CAP`] lines per page load and [`RUN_CAP`] per run, with
/// one WARN at the page cap of each page load and one at the run cap.
#[derive(Debug, Default)]
pub struct Caps {
    page: u32,
    run: u32,
    page_warned: bool,
    run_warned: bool,
}

impl Caps {
    /// Caps with nothing written yet.
    pub fn new() -> Caps {
        Caps::default()
    }

    /// What to do with the next message, counting it when it is written.
    pub fn admit(&mut self) -> Admit {
        if self.run >= RUN_CAP {
            return warn_once(&mut self.run_warned);
        }
        if self.page >= PAGE_CAP {
            return warn_once(&mut self.page_warned);
        }
        self.page += 1;
        self.run += 1;
        Admit::Write
    }

    /// A new page has committed: its count starts again; the run's does
    /// not.
    pub fn page_loaded(&mut self) {
        self.page = 0;
        self.page_warned = false;
    }
}

/// `WarnThenDrop` the first time, then `Drop`.
fn warn_once(warned: &mut bool) -> Admit {
    if *warned {
        Admit::Drop
    } else {
        *warned = true;
        Admit::WarnThenDrop
    }
}

/// The run's relay: its caps, shared by the window's page loads and each
/// system's message source.
#[derive(Debug, Default)]
pub struct Relay {
    caps: Mutex<Caps>,
}

impl Relay {
    /// A relay with nothing written yet.
    pub fn new() -> Arc<Relay> {
        Arc::new(Relay::default())
    }

    /// The main frame has committed a page.
    pub fn page_loaded(&self) {
        lock(&self.caps).page_loaded();
    }

    /// Logs a message the page sent, under the caps; `None`, a message that
    /// was not accepted, writes nothing and counts for nothing.
    pub fn take(&self, m: Option<RelayMessage>) {
        let Some(m) = m else {
            return;
        };
        let admit = lock(&self.caps).admit();
        match admit {
            Admit::Write => {
                let (level, line) = relay_line(&m);
                debug::log(level, &line);
            }
            Admit::WarnThenDrop => debug::log(Level::Warn, CAPPED),
            Admit::Drop => {}
        }
    }
}

#[cfg(test)]
#[path = "unit_tests/relay.rs"]
mod tests;
