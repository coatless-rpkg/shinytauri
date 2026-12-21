use super::*;
use crate::debug;

fn message(level: RelayLevel, text: &str) -> Option<RelayMessage> {
    Some(RelayMessage {
        level,
        message: text.to_string(),
    })
}

/// Only a level word and a string, and nothing else, are taken.
#[test]
fn only_the_narrow_shape_is_taken() {
    assert_eq!(
        parse_message(r#"{"level":"error","message":"boom"}"#),
        message(RelayLevel::Error, "boom")
    );
    let levels = [
        ("warn", RelayLevel::Warn),
        ("exception", RelayLevel::Exception),
        ("rejection", RelayLevel::Rejection),
    ];
    for (word, level) in levels {
        let json = format!(r#"{{"level":"{word}","message":"boom"}}"#);
        assert_eq!(parse_message(&json), message(level, "boom"), "{word}");
    }
    let refused = [
        r#"{"level":"log","message":"boom"}"#,
        r#"{"level":"info","message":"boom"}"#,
        r#"{"level":"error","message":1}"#,
        r#"{"level":"error","message":"boom","x":1}"#,
        r#"{"level":"error"}"#,
        r#"["error","boom"]"#,
        "boom",
    ];
    for json in refused {
        assert_eq!(parse_message(json), None, "{json}");
    }
}

/// One message is one line, cut before it is
/// escaped.
#[test]
fn lines_are_escaped_and_cut() {
    let (_, line) = relay_line(&RelayMessage {
        level: RelayLevel::Error,
        message: "a\nb".to_string(),
    });
    assert_eq!(line, "[renderer] a\\u{a}b");

    let long = "x".repeat(2500);
    let (_, line) = relay_line(&RelayMessage {
        level: RelayLevel::Warn,
        message: long,
    });
    assert_eq!(
        line,
        format!(
            "[renderer] {}... (cut from 2500 characters)",
            "x".repeat(2000)
        )
    );
    assert_eq!(MESSAGE_MAX, 2000);
}

/// 100 lines per page load and 1000 per run, with
/// one WARN at the page cap of each page and one at the run cap.
#[test]
fn caps_hold_per_page_and_per_run() {
    assert_eq!((PAGE_CAP, RUN_CAP), (100, 1000));
    let mut caps = Caps::new();
    for _ in 0..2 {
        for n in 1..=100 {
            assert_eq!(caps.admit(), Admit::Write, "message {n}");
        }
        assert_eq!(caps.admit(), Admit::WarnThenDrop);
        assert_eq!(caps.admit(), Admit::Drop);
        caps.page_loaded();
    }

    let mut caps = Caps::new();
    for page in 1..=10 {
        for n in 1..=100 {
            assert_eq!(caps.admit(), Admit::Write, "page {page}, message {n}");
        }
        caps.page_loaded();
    }
    assert_eq!(caps.admit(), Admit::WarnThenDrop, "message 1001");
    for _ in 0..5 {
        assert_eq!(caps.admit(), Admit::Drop);
    }
    caps.page_loaded();
    assert_eq!(caps.admit(), Admit::Drop, "the next page");
}

/// WebView2's Runtime events give the pairs the page
/// script posts.
#[test]
fn devtools_events_give_the_same_pairs() {
    let error = r#"{"type":"error","args":[{"type":"string","value":"a"},{"type":"number","value":1,"description":"1"}]}"#;
    assert_eq!(
        from_console_api_called(error),
        message(RelayLevel::Error, "a 1")
    );
    let warning = r#"{"type":"warning","args":[{"type":"string","value":"a"}]}"#;
    assert_eq!(
        from_console_api_called(warning),
        message(RelayLevel::Warn, "a")
    );
    let log = r#"{"type":"log","args":[{"type":"string","value":"a"}]}"#;
    assert_eq!(from_console_api_called(log), None);
    // A value that is not text, then only a type.
    let others = r#"{"type":"error","args":[{"type":"boolean","value":true},{"type":"object","subtype":"null","value":null},{"type":"undefined"}]}"#;
    assert_eq!(
        from_console_api_called(others),
        message(RelayLevel::Error, "true null undefined")
    );
    assert_eq!(from_console_api_called("not json"), None);

    let thrown =
        r#"{"exceptionDetails":{"text":"Uncaught","exception":{"description":"Error: boom"}}}"#;
    assert_eq!(
        from_exception_thrown(thrown),
        message(RelayLevel::Exception, "Error: boom")
    );
    let bare = r#"{"exceptionDetails":{"text":"Uncaught"}}"#;
    assert_eq!(
        from_exception_thrown(bare),
        message(RelayLevel::Exception, "Uncaught")
    );
    assert_eq!(from_exception_thrown("{}"), None);
}

/// The address goes through `shorten_for_log`, and the
/// line stays one line.
#[test]
fn load_failures_name_the_address() {
    assert_eq!(
        load_failure_line("https://x.invalid/", "Could not resolve host", -1003),
        "[renderer] failed to load https://x.invalid/: Could not resolve host (-1003)"
    );
    assert_eq!(
        load_failure_line("https://x.invalid/\n", WEBVIEW2_DESCRIPTION, 13),
        "[renderer] failed to load https://x.invalid/\\u{a}: WebView2 error status (13)"
    );
    let long = format!("https://x.invalid/{}", "a".repeat(300));
    assert!(
        load_failure_line(&long, "d", 1).contains("... (cut from 318 characters): d (1)"),
        "{}",
        load_failure_line(&long, "d", 1)
    );
}

/// R's messages under shinylive are no errors of the page.
#[test]
fn output_of_r_or_python_is_info() {
    let line = |level, text: &str| relay_line(&message(level, text).unwrap());
    let (level, text) = line(
        RelayLevel::Error,
        "preload error:Loading required package: shiny",
    );
    assert!(matches!(level, Level::Info));
    assert_eq!(text, "[renderer] Loading required package: shiny");

    for (kind, text) in [
        (RelayLevel::Error, "a preload error:x"),
        (RelayLevel::Exception, "preload error:x"),
    ] {
        let (level, line) = line(kind, text);
        assert!(matches!(level, Level::Error), "{text}");
        assert_eq!(line, format!("[renderer] {text}"));
    }
}

/// Each taken message is an ERROR line until a cap, which gives
/// the WARN; a message that was not taken gives nothing.
#[test]
fn the_relay_logs_until_a_cap() {
    debug::set_quiet_stderr(true);
    let watch = debug::watch_log();
    let relay = Relay::new();
    for _ in 0..=PAGE_CAP {
        relay.take(message(RelayLevel::Warn, "relay test\nline"));
    }
    relay.take(None);
    relay.page_loaded();
    relay.take(message(RelayLevel::Error, "relay test\nline"));

    let lines = watch.lines();
    let written = lines
        .iter()
        .filter(|line| *line == "ERROR [renderer] relay test\\u{a}line")
        .count();
    assert_eq!(written, 101);
    let capped = lines
        .iter()
        .filter(|line| *line == "WARN [renderer] Further console messages are not logged")
        .count();
    assert_eq!(capped, 1, "{lines:?}");
}

/// The page script posts to the handler the wrapper adds.
#[test]
fn the_script_posts_to_the_wrappers_handler() {
    assert_eq!(HANDLER, "shinytauriConsole");
    assert!(RELAY_JS.contains(&format!("'{HANDLER}'")));
}

/// On Linux wry hands the relay's posts to Tauri's IPC too, which
/// cannot read them and answers in the page with `console.error("JSON
/// error: <serde's error>")` (tauri-2.13.0 `src/ipc/protocol.rs:236-245`,
/// `:422-429`; `src/error.rs:50`). The script skips a message holding
/// that answer's text. This checks serde's words for a missing first
/// field named `cmd`, read from Tauri's source, not Tauri's own prefix
/// or struct; the script's post budget ends a loop whatever the text.
#[test]
fn tauris_answer_to_a_post_is_the_text_the_script_skips() {
    #[derive(serde::Deserialize)]
    struct Message {
        #[allow(dead_code)]
        cmd: String,
    }
    let body = r#"{"level":"error","message":"boom"}"#;
    let error = serde_json::from_str::<Message>(body)
        .err()
        .expect("not a Tauri message");
    assert_eq!(
        format!("JSON error: {error}"),
        "JSON error: missing field `cmd` at line 1 column 34"
    );
    assert!(RELAY_JS.contains(r"/JSON error: missing field `cmd` at line \d+ column \d+/;"));
}

/// The script posts at most what the wrapper still writes for one page
/// load: [`PAGE_CAP`] lines and the cap's WARN. So a loop the page sets
/// off ends at the page cap, whatever its text.
#[test]
fn the_script_posts_at_most_what_a_page_load_writes() {
    assert!(
        RELAY_JS.contains(&format!("var BUDGET = {};", PAGE_CAP + 1)),
        "relay.js's BUDGET is not PAGE_CAP + 1"
    );
}
