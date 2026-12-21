use super::*;
use std::time::Duration;

use tokio::sync::oneshot::error::{RecvError, TryRecvError};

fn install(lib_path: Option<&str>) -> LifecycleAction {
    LifecycleAction::Install {
        lib_path: lib_path.map(str::to_string),
    }
}

fn select_runtime(path: &str) -> LifecycleAction {
    LifecycleAction::SelectRuntime {
        runtime_path: Some(path.to_string()),
    }
}

fn answered(action: LifecycleAction, source: Source) -> Answered {
    Answered { action, source }
}

#[test]
fn actions_are_read_by_type() {
    let a = |s: &str| serde_json::from_str::<LifecycleAction>(s);
    assert_eq!(a(r#"{"type":"retry"}"#).unwrap(), LifecycleAction::Retry);
    assert_eq!(
        a(r#"{"type":"install","libPath":"/x"}"#).unwrap(),
        LifecycleAction::Install {
            lib_path: Some("/x".into())
        }
    );
    assert_eq!(
        a(r#"{"type":"select_app","appId":"a"}"#).unwrap(),
        LifecycleAction::SelectApp {
            app_id: Some("a".into())
        }
    );
    assert!(a(r#"{"type":"nope"}"#).is_err());
}

/// Every action is acted on, so none names a later one; each still
/// names its type.
#[test]
fn no_action_arrives_later() {
    let cases = [
        (r#"{"type":"retry"}"#, "retry"),
        (r#"{"type":"quit"}"#, "quit"),
        (r#"{"type":"install"}"#, "install"),
        (r#"{"type":"skip_install"}"#, "skip_install"),
        (
            r#"{"type":"select_runtime","runtimePath":"/r"}"#,
            "select_runtime",
        ),
        (r#"{"type":"select_app"}"#, "select_app"),
        (r#"{"type":"back_to_launcher"}"#, "back_to_launcher"),
    ];
    for (json, name) in cases {
        let action: LifecycleAction = serde_json::from_str(json).unwrap();
        assert_eq!(action.name(), name, "{json}");
    }
    assert_eq!(
        serde_json::from_str::<LifecycleAction>(r#"{"type":"install"}"#).unwrap(),
        LifecycleAction::Install { lib_path: None }
    );
}

#[test]
fn each_prompt_takes_its_own_actions() {
    assert_eq!(install(None).prompt_kind(), Some(PromptKind::Install));
    assert_eq!(
        LifecycleAction::SkipInstall.prompt_kind(),
        Some(PromptKind::Install)
    );
    assert_eq!(
        select_runtime("/r").prompt_kind(),
        Some(PromptKind::Runtime)
    );
    for other in [
        LifecycleAction::Retry,
        LifecycleAction::Quit,
        LifecycleAction::SelectApp { app_id: None },
        LifecycleAction::BackToLauncher,
    ] {
        assert_eq!(other.prompt_kind(), None, "{other:?}");
    }
}

#[test]
fn a_page_answer_reaches_the_pending_prompt() {
    let prompts = Prompts::new(vec![]);
    let mut rx = prompts.ask(PromptKind::Install, 3, Phase::AwaitingInstallConfirmation);
    assert_eq!(prompts.pending(), Some((PromptKind::Install, 3)));
    let answer = install(Some("app-local"));
    assert_eq!(
        prompts.deliver(answer.clone(), Source::Page),
        Delivery::Delivered
    );
    assert_eq!(rx.try_recv(), Ok(answered(answer, Source::Page)));
    assert_eq!(prompts.pending(), None);
}

#[test]
fn a_page_answer_of_the_other_kind_is_dropped() {
    let prompts = Prompts::new(vec![]);
    let mut rx = prompts.ask(PromptKind::Runtime, 2, Phase::RuntimeVersionsFound);
    assert_eq!(
        prompts.deliver(LifecycleAction::SkipInstall, Source::Page),
        Delivery::OtherKind
    );
    assert_eq!(prompts.pending(), Some((PromptKind::Runtime, 2)));
    assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn an_answer_with_no_prompt_is_dropped() {
    let prompts = Prompts::new(vec![]);
    assert_eq!(
        prompts.deliver(LifecycleAction::SkipInstall, Source::Page),
        Delivery::NoPrompt
    );
}

#[test]
fn a_prompt_whose_start_has_gone_takes_no_answer() {
    let prompts = Prompts::new(vec![]);
    drop(prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation));
    assert_eq!(prompts.pending(), None);
    assert_eq!(
        prompts.deliver(LifecycleAction::SkipInstall, Source::Page),
        Delivery::NoPrompt
    );
}

#[test]
fn a_new_prompt_replaces_the_old_one() {
    let prompts = Prompts::new(vec![]);
    let mut old = prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    let _new = prompts.ask(PromptKind::Runtime, 2, Phase::RuntimeVersionsFound);
    assert_eq!(old.try_recv(), Err(TryRecvError::Closed));
    assert_eq!(prompts.pending(), Some((PromptKind::Runtime, 2)));
}

#[test]
fn preset_answers_are_used_in_order() {
    let prompts = Prompts::new(vec![LifecycleAction::SkipInstall, select_runtime("/r")]);
    let mut first = prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(
        first.try_recv(),
        Ok(answered(LifecycleAction::SkipInstall, Source::Preset))
    );
    let mut second = prompts.ask(PromptKind::Runtime, 1, Phase::RuntimeVersionsFound);
    assert_eq!(
        second.try_recv(),
        Ok(answered(select_runtime("/r"), Source::Preset))
    );
    assert_eq!(prompts.pending(), None);
    // With the list used up, the prompt waits for the page.
    let mut third = prompts.ask(PromptKind::Install, 2, Phase::AwaitingInstallConfirmation);
    assert_eq!(third.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(prompts.pending(), Some((PromptKind::Install, 2)));
}

/// The prompts of every backend take from one list, in order.
#[test]
fn presets_are_one_queue_for_every_prompts() {
    let presets = Presets::new(vec![install(None), LifecycleAction::Retry]);
    let first = Prompts::with_presets(presets.clone());
    let second = Prompts::with_presets(presets.clone());
    let mut a = first.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(a.try_recv(), Ok(answered(install(None), Source::Preset)));
    let mut b = second.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(
        b.try_recv(),
        Ok(answered(LifecycleAction::Retry, Source::Preset))
    );
    assert_eq!(presets.len(), 0);
}

/// An answer that does not fit the launcher or an app page is
/// left for a later point.
#[test]
fn next_if_leaves_an_answer_that_does_not_fit() {
    let presets = Presets::new(vec![LifecycleAction::BackToLauncher]);
    let select_app = |a: &LifecycleAction| matches!(a, LifecycleAction::SelectApp { .. });
    assert_eq!(presets.next_if(select_app), None);
    assert_eq!(presets.len(), 1);
    assert_eq!(
        presets.next_if(|a| *a == LifecycleAction::BackToLauncher),
        Some(LifecycleAction::BackToLauncher)
    );
    assert_eq!(presets.len(), 0);
    assert_eq!(presets.next(), None);
}

#[test]
fn a_preset_answer_of_the_wrong_kind_still_reaches_the_start() {
    let prompts = Prompts::new(vec![LifecycleAction::SkipInstall]);
    let mut rx = prompts.ask(PromptKind::Runtime, 1, Phase::RuntimeVersionsFound);
    assert_eq!(
        rx.try_recv(),
        Ok(answered(LifecycleAction::SkipInstall, Source::Preset))
    );
}

#[tokio::test]
async fn drop_pending_closes_the_receiver() {
    let prompts = Prompts::new(vec![]);
    let rx = prompts.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    prompts.drop_pending();
    let settled = tokio::time::timeout(Duration::from_secs(5), rx).await;
    let got = settled.expect("the receiver settles");
    assert!(matches!(got, Err(RecvError { .. })), "{got:?}");
    assert_eq!(prompts.pending(), None);
}

#[test]
fn clones_share_the_pending_prompt() {
    let p = Prompts::new(vec![]);
    let q = p.clone();
    let _rx = q.ask(PromptKind::Install, 1, Phase::AwaitingInstallConfirmation);
    assert_eq!(
        p.deliver(LifecycleAction::SkipInstall, Source::Page),
        Delivery::Delivered
    );
    assert_eq!(q.pending(), None);
}

#[test]
fn actions_serialize_as_the_page_sends_them() {
    let json = |action: LifecycleAction| serde_json::to_string(&action).unwrap();
    assert_eq!(json(install(None)), r#"{"type":"install"}"#);
    assert_eq!(
        json(install(Some("app-local"))),
        r#"{"type":"install","libPath":"app-local"}"#
    );
    assert_eq!(
        json(select_runtime("/r")),
        r#"{"type":"select_runtime","runtimePath":"/r"}"#
    );
}

#[test]
fn answers_are_read_only_from_cargo_output() {
    let skip = r#"[{"type":"skip_install"}]"#;
    assert_eq!(preset_answers(Some(skip), false), Ok(vec![]));
    assert_eq!(
        preset_answers(Some(skip), true),
        Ok(vec![LifecycleAction::SkipInstall])
    );
    assert!(preset_answers(Some("{"), true).is_err());
    assert_eq!(preset_answers(None, true), Ok(vec![]));
    assert_eq!(preset_answers(Some(""), true), Ok(vec![]));
}

#[test]
fn answers_are_a_json_list_of_actions() {
    assert_eq!(parse_answers("[]"), Ok(vec![]));
    assert_eq!(
        parse_answers(r#"[{"type":"install","libPath":"app-local"},{"type":"skip_install"}]"#),
        Ok(vec![
            install(Some("app-local")),
            LifecycleAction::SkipInstall
        ])
    );
    for text in [
        r#"{"type":"skip_install"}"#,
        r#"[{"type":"nope"}]"#,
        "",
        "null",
    ] {
        assert!(parse_answers(text).is_err(), "{text:?}");
    }
}

#[test]
fn refused_answer_text() {
    assert_eq!(
        refused_answer_message(&LifecycleAction::SkipInstall, Phase::RuntimeVersionsFound),
        r#"SHINYTAURI_ANSWERS: the answer {"type":"skip_install"} does not fit runtime_versions_found"#
    );
}
