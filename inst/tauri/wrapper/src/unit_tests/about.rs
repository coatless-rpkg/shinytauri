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
