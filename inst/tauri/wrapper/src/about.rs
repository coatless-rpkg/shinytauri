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
mod tests {
    use super::*;

    /// Version 1.2.3 of `Demo` with every About setting.
    fn full() -> AboutInput {
        let set = |text: &str| Some(text.to_owned());
        AboutInput {
            name: "Demo".to_owned(),
            version: "1.2.3".to_owned(),
            about: AboutSettings {
                description: set("A tool"),
                author: set("Jane"),
                email: set("jane@example.org"),
                homepage: set("https://example.org/demo"),
                copyright: set("(c) 2026"),
            },
        }
    }

    /// Version 1.0.0 of `Demo` with no About setting.
    fn bare() -> AboutInput {
        AboutInput {
            name: "Demo".to_owned(),
            version: "1.0.0".to_owned(),
            about: AboutSettings::default(),
        }
    }

    /// The version first, a blank line before each line that is set,
    /// and what built the app last.
    #[test]
    fn the_detail_has_upstreams_lines() {
        assert_eq!(
            detail(&full()),
            "Version 1.2.3\n\nA tool\n\nAuthor: Jane\n\n(c) 2026\n\nBuilt with shinytauri"
        );
        assert_eq!(detail(&bare()), "Version 1.0.0\n\nBuilt with shinytauri");
    }

    /// OK always, and a button for each address that is set.
    #[test]
    fn buttons_follow_the_settings() {
        let with = |homepage: bool, email: bool| {
            let mut about = full().about;
            about.homepage = about.homepage.filter(|_| homepage);
            about.email = about.email.filter(|_| email);
            buttons(&about)
        };
        assert_eq!(with(false, false), [Button::Ok]);
        assert_eq!(with(true, false), [Button::Ok, Button::VisitWebsite]);
        assert_eq!(with(false, true), [Button::Ok, Button::Email]);
        assert_eq!(
            with(true, true),
            [Button::Ok, Button::VisitWebsite, Button::Email]
        );
        assert_eq!(Button::Ok.label(), "OK");
        assert_eq!(Button::VisitWebsite.label(), "Visit Website");
        assert_eq!(Button::Email.label(), "Email");
    }

    /// The website opens as it is set, the email as a `mailto:`
    /// address, and OK opens nothing.
    #[test]
    fn email_opens_mailto() {
        let about = full().about;
        assert_eq!(
            target(Button::Email, &about).as_deref(),
            Some("mailto:jane@example.org")
        );
        assert_eq!(
            target(Button::VisitWebsite, &about).as_deref(),
            Some("https://example.org/demo")
        );
        assert_eq!(target(Button::Ok, &about), None);
        assert_eq!(target(Button::Email, &bare().about), None);
        assert_eq!(target(Button::VisitWebsite, &bare().about), None);
    }

    /// MacOS shows the title as the dialog's bold text, Windows and
    /// Linux as its caption.
    #[test]
    fn the_title_is_the_name_on_macos() {
        assert_eq!(title("Demo", Os::Mac), "Demo");
        assert_eq!(title("Demo", Os::Windows), "About Demo");
        assert_eq!(title("Demo", Os::Linux), "About Demo");
    }

    /// The panel's credits are the description and the author, and
    /// its name, version and copyright are fields of their own.
    #[test]
    fn the_panel_credits_join_description_and_author() {
        let mut input = full();
        assert_eq!(credits(&input).as_deref(), Some("A tool\nAuthor: Jane"));
        let panel = panel_metadata(&input);
        assert_eq!(panel.name.as_deref(), Some("Demo"));
        assert_eq!(panel.version.as_deref(), Some("1.2.3"));
        assert_eq!(panel.copyright.as_deref(), Some("(c) 2026"));
        assert_eq!(panel.credits.as_deref(), Some("A tool\nAuthor: Jane"));
        assert_eq!(panel.short_version, None);
        assert!(panel.icon.is_none());

        input.about.description = None;
        assert_eq!(credits(&input).as_deref(), Some("Author: Jane"));
        assert_eq!(credits(&bare()), None);
        assert_eq!(panel_metadata(&bare()).credits, None);
    }

    /// No text is escaped or cut.
    #[test]
    fn about_text_passes_through_unchanged() {
        let text = r#"say "hi" \ é"#;
        let mut input = bare();
        input.about.description = Some(text.to_owned());
        assert_eq!(
            detail(&input),
            format!("Version 1.0.0\n\n{text}\n\nBuilt with shinytauri")
        );
        assert_eq!(credits(&input).as_deref(), Some(text));
    }

    /// The labels of `dialog_buttons`, in order.
    fn labels(buttons: MessageButtons) -> Vec<String> {
        match buttons {
            MessageButtons::OkCustom(a) => vec![a],
            MessageButtons::OkCancelCustom(a, b) => vec![a, b],
            MessageButtons::YesNoCancelCustom(a, b, c) => vec![a, b, c],
            other => panic!("{other:?} has no labels of ours"),
        }
    }

    /// OK comes first, and is the default, on macOS and Windows; on
    /// Linux it comes last, in rfd's Cancel slot.
    #[test]
    fn ok_takes_the_slot_a_closed_dialog_answers() {
        let about = full().about;
        for os in [Os::Mac, Os::Windows] {
            assert_eq!(
                labels(dialog_buttons(&shown_order(&about, os))),
                ["OK", "Visit Website", "Email"],
                "{os:?}"
            );
        }
        assert_eq!(
            labels(dialog_buttons(&shown_order(&about, Os::Linux))),
            ["Visit Website", "Email", "OK"]
        );
        let mut mail_only = about;
        mail_only.homepage = None;
        assert_eq!(
            labels(dialog_buttons(&shown_order(&mail_only, Os::Linux))),
            ["Email", "OK"]
        );
        for os in [Os::Mac, Os::Windows, Os::Linux] {
            assert_eq!(
                labels(dialog_buttons(&shown_order(&bare().about, os))),
                ["OK"],
                "{os:?}"
            );
        }
    }

    /// Each button is read from what rfd gives for it, by label on
    /// macOS and Windows and by slot on Linux, and a closed dialog is OK.
    #[test]
    fn a_closed_dialog_opens_nothing() {
        let about = full().about;
        for os in [Os::Mac, Os::Windows] {
            let shown = shown_order(&about, os);
            for button in &shown {
                let named = MessageDialogResult::Custom(button.label().to_owned());
                assert_eq!(chosen(&named, &shown), *button, "{os:?}");
            }
            assert_eq!(chosen(&MessageDialogResult::Cancel, &shown), Button::Ok);
        }

        let three = shown_order(&about, Os::Linux);
        assert_eq!(
            chosen(&MessageDialogResult::Yes, &three),
            Button::VisitWebsite
        );
        assert_eq!(chosen(&MessageDialogResult::No, &three), Button::Email);
        assert_eq!(chosen(&MessageDialogResult::Cancel, &three), Button::Ok);

        let mut mail_only = about;
        mail_only.homepage = None;
        let two = shown_order(&mail_only, Os::Linux);
        assert_eq!(chosen(&MessageDialogResult::Ok, &two), Button::Email);
        assert_eq!(chosen(&MessageDialogResult::Cancel, &two), Button::Ok);

        let one = shown_order(&bare().about, Os::Linux);
        assert_eq!(chosen(&MessageDialogResult::Ok, &one), Button::Ok);
        assert_eq!(chosen(&MessageDialogResult::Cancel, &one), Button::Ok);
    }

    /// A target opens through the browser opener, and one that is no
    /// address leaves the ERROR.
    #[test]
    fn a_target_that_is_no_address_is_an_error() {
        debug::set_quiet_stderr(true);
        let watch = debug::watch_log();
        open_target("mailto:jane@about-test.example", true);
        open_target("about-test no address", true);
        let lines = watch.lines();
        for line in [
            "DEBUG Would open in the browser: mailto:jane@about-test.example",
            "ERROR About dialog failed: relative URL without a base",
        ] {
            assert!(lines.iter().any(|l| l == line), "{line} in {lines:#?}");
        }
    }
}
