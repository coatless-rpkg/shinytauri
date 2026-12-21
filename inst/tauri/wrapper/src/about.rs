//! About: the text and buttons of Help > About's dialog, how
//! its answer reads, and the details of the macOS app menu's About panel.

use rfd::{MessageButtons, MessageDialogResult};
use tauri::menu::AboutMetadata;
use tauri::{AppHandle, Manager, async_runtime};
use url::Url;

use crate::app::AppState;
use crate::config::AboutSettings;
use crate::debug::{self, Level};
use crate::r_launch::Os;
use crate::shell::{MAIN_LABEL, open_in_browser};

/// The dialog's last line.
const BUILT_WITH: &str = "Built with shinytauri";

/// What both Abouts show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AboutInput {
    pub name: String,
    pub version: String,
    pub about: AboutSettings,
}

/// The dialog's text: the version, the description, the author and
/// the copyright that are set, and what built the app, with a blank line
/// between them.
pub fn detail(input: &AboutInput) -> String {
    let about = &input.about;
    let mut blocks = vec![format!("Version {}", input.version)];
    blocks.extend(about.description.clone());
    blocks.extend(author_line(about));
    blocks.extend(about.copyright.clone());
    blocks.push(BUILT_WITH.to_owned());
    blocks.join("\n\n")
}

/// `Author: <author>`, or `None` with no author set.
fn author_line(about: &AboutSettings) -> Option<String> {
    about.author.as_ref().map(|name| format!("Author: {name}"))
}

/// A button of the dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    /// Closes the dialog.
    Ok,
    /// Opens the app's homepage.
    VisitWebsite,
    /// Opens a mail to the author.
    Email,
}

impl Button {
    /// The button's text, which rfd also names it by.
    pub fn label(self) -> &'static str {
        match self {
            Button::Ok => "OK",
            Button::VisitWebsite => "Visit Website",
            Button::Email => "Email",
        }
    }
}

/// The dialog's buttons: OK, then one for each address that is set.
pub fn buttons(about: &AboutSettings) -> Vec<Button> {
    let mut buttons = vec![Button::Ok];
    if about.homepage.is_some() {
        buttons.push(Button::VisitWebsite);
    }
    if about.email.is_some() {
        buttons.push(Button::Email);
    }
    buttons
}

/// The address `button` opens, or `None` when it opens nothing.
pub fn target(button: Button, about: &AboutSettings) -> Option<String> {
    match button {
        Button::Ok => None,
        Button::VisitWebsite => about.homepage.clone(),
        Button::Email => about.email.as_ref().map(|email| format!("mailto:{email}")),
    }
}

/// The dialog's title: the name alone on macOS, where it is the
/// dialog's bold text, and `About <name>` elsewhere, where it is the
/// caption.
pub fn title(name: &str, os: Os) -> String {
    match os {
        Os::Mac => name.to_owned(),
        Os::Windows | Os::Linux => format!("About {name}"),
    }
}

/// The macOS panel's credits: the description and the author, one
/// line each, or `None` with neither set.
pub fn credits(input: &AboutInput) -> Option<String> {
    let lines: Vec<String> = input
        .about
        .description
        .clone()
        .into_iter()
        .chain(author_line(&input.about))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// What the macOS app menu's About panel shows.
pub fn panel_metadata(input: &AboutInput) -> AboutMetadata<'static> {
    AboutMetadata {
        name: Some(input.name.clone()),
        version: Some(input.version.clone()),
        copyright: input.about.copyright.clone(),
        credits: credits(input),
        ..AboutMetadata::default()
    }
}

/// The buttons in the order the dialog shows them: OK first on macOS and
/// Windows, where the first button is the default, and last on Linux, where
/// the last label takes the Cancel slot, which Escape and the close button
/// also answer. So closing the dialog never opens an address.
fn shown_order(about: &AboutSettings, os: Os) -> Vec<Button> {
    let mut shown = buttons(about);
    if os == Os::Linux {
        shown.rotate_left(1);
    }
    shown
}

/// rfd's buttons for `shown`, which holds one to three.
fn dialog_buttons(shown: &[Button]) -> MessageButtons {
    let label = |button: &Button| button.label().to_owned();
    match shown {
        [a, b, c, ..] => MessageButtons::YesNoCancelCustom(label(a), label(b), label(c)),
        [a, b] => MessageButtons::OkCancelCustom(label(a), label(b)),
        _ => MessageButtons::OkCustom(label(&Button::Ok)),
    }
}

/// The button the dialog's `result` means. macOS and Windows give
/// `Custom(<label>)` for a button and `Cancel` for a closed dialog. Linux
/// gives the button's slot: `Ok` or `Yes` for the first, `No` for the second
/// of three, and `Cancel` for the last and for a closed dialog.
fn chosen(result: &MessageDialogResult, shown: &[Button]) -> Button {
    let button = match result {
        MessageDialogResult::Custom(label) => shown.iter().find(|b| b.label() == label),
        MessageDialogResult::Ok | MessageDialogResult::Yes => shown.first(),
        MessageDialogResult::No => shown.get(1),
        MessageDialogResult::Cancel => None,
    };
    button.copied().unwrap_or(Button::Ok)
}

/// Opens `target` in the browser or mail client, or logs an ERROR when it
/// is no address.
fn open_target(target: &str, no_open: bool) {
    match Url::parse(target) {
        Ok(url) => open_in_browser(&url, no_open),
        Err(err) => debug::log(Level::Error, &format!("About dialog failed: {err}")),
    }
}

/// Shows Help > About's dialog. Called on the main thread, as the
/// quit question is, with the main window taken by its label as the
/// dialog's parent. The answer is awaited in a task, which opens the chosen
/// button's address.
pub fn show(app: &AppHandle) {
    let state = app.state::<AppState>();
    let input = AboutInput {
        name: state.app_name.clone(),
        version: state.app_version.clone(),
        about: state.settings.about.clone(),
    };
    let no_open = state.no_open;
    let os = Os::current();
    let shown = shown_order(&input.about, os);
    let mut dialog = rfd::AsyncMessageDialog::new()
        .set_level(rfd::MessageLevel::Info)
        .set_title(title(&input.name, os))
        .set_description(detail(&input))
        .set_buttons(dialog_buttons(&shown));
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        dialog = dialog.set_parent(&window);
    }
    let answer = dialog.show();
    async_runtime::spawn(async move {
        let button = chosen(&answer.await, &shown);
        if let Some(target) = target(button, &input.about) {
            open_target(&target, no_open);
        }
    });
}

#[cfg(test)]
#[path = "unit_tests/about.rs"]
mod tests;
