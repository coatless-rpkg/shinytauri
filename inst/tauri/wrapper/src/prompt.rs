//! The buttons of the shell pages, and the prompt a start waits on for the
//! install and runtime answers.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::debug::{self, Level};
use crate::status::Phase;

/// A button on a shell page, tagged by `type`, in the page's own JSON.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LifecycleAction {
    Retry,
    Quit,
    Install {
        #[serde(rename = "libPath", skip_serializing_if = "Option::is_none")]
        lib_path: Option<String>,
    },
    SkipInstall,
    SelectRuntime {
        #[serde(rename = "runtimePath", skip_serializing_if = "Option::is_none")]
        runtime_path: Option<String>,
    },
    SelectApp {
        #[serde(rename = "appId", skip_serializing_if = "Option::is_none")]
        app_id: Option<String>,
    },
    BackToLauncher,
}

impl LifecycleAction {
    /// The action's `type`, such as `skip_install`.
    pub fn name(&self) -> &'static str {
        match self {
            LifecycleAction::Retry => "retry",
            LifecycleAction::Quit => "quit",
            LifecycleAction::Install { .. } => "install",
            LifecycleAction::SkipInstall => "skip_install",
            LifecycleAction::SelectRuntime { .. } => "select_runtime",
            LifecycleAction::SelectApp { .. } => "select_app",
            LifecycleAction::BackToLauncher => "back_to_launcher",
        }
    }

    /// The prompt that takes it: `install` and `skip_install` answer the
    /// install prompt, `select_runtime` the runtime picker.
    pub fn prompt_kind(&self) -> Option<PromptKind> {
        match self {
            LifecycleAction::Install { .. } | LifecycleAction::SkipInstall => {
                Some(PromptKind::Install)
            }
            LifecycleAction::SelectRuntime { .. } => Some(PromptKind::Runtime),
            _ => None,
        }
    }

    /// The action as the page sends it, such as `{"type":"skip_install"}`.
    pub(crate) fn to_json(&self) -> String {
        // A derived enum of strings always serializes; the name stands in
        // only to avoid a panic.
        serde_json::to_string(self).unwrap_or_else(|_| self.name().to_string())
    }
}

/// What a start waits for an answer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// `awaiting_install_confirmation`: Install or Skip.
    Install,
    /// `runtime_versions_found`: the runtime picker.
    Runtime,
}

/// Where an answer came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A button on the page.
    Page,
    /// `SHINYTAURI_ANSWERS`.
    Preset,
}

/// An answer, as the waiting start receives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answered {
    pub action: LifecycleAction,
    pub source: Source,
}

/// What [`Prompts::deliver`] did with an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// The waiting start has it.
    Delivered,
    /// No prompt is waiting; the answer is dropped.
    NoPrompt,
    /// The prompt waiting is for another step; the answer is dropped and the
    /// prompt keeps waiting.
    OtherKind,
}

/// The preset answers of a run, in order. Clones share the one list,
/// so in a suite every backend's prompt and the controller take from it in
/// turn.
#[derive(Clone)]
pub struct Presets(Arc<Mutex<VecDeque<LifecycleAction>>>);

impl Presets {
    /// The list `answers`, first answer first.
    pub fn new(answers: Vec<LifecycleAction>) -> Presets {
        Presets(Arc::new(Mutex::new(answers.into())))
    }

    /// Takes the next answer, whatever it is: the rule at a prompt, where
    /// the waiting start judges it.
    pub fn next(&self) -> Option<LifecycleAction> {
        self.lock().pop_front()
    }

    /// Takes the next answer only when `fits` accepts it, and otherwise
    /// leaves it for a later point.
    pub fn next_if(&self, fits: impl FnOnce(&LifecycleAction) -> bool) -> Option<LifecycleAction> {
        let mut answers = self.lock();
        if answers.front().is_some_and(fits) {
            answers.pop_front()
        } else {
            None
        }
    }

    /// How many answers are left.
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no answer is left.
    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<LifecycleAction>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One backend's prompt: at most one waits at a time. Clones share
/// it; the preset answers it takes may be shared further.
#[derive(Clone)]
pub struct Prompts {
    pending: Arc<Mutex<Option<Pending>>>,
    presets: Presets,
}

/// The prompt a start waits on.
struct Pending {
    kind: PromptKind,
    generation: u64,
    answer: oneshot::Sender<Answered>,
}

impl Prompts {
    /// No prompt waiting, and `preset` to answer the next prompts in order: [`Prompts::with_presets`] on a list of its own.
    pub fn new(preset: Vec<LifecycleAction>) -> Prompts {
        Prompts::with_presets(Presets::new(preset))
    }

    /// No prompt waiting, and the next prompts answered from `presets` in
    /// order, which other prompts may share.
    pub fn with_presets(presets: Presets) -> Prompts {
        Prompts {
            pending: Arc::new(Mutex::new(None)),
            presets,
        }
    }

    /// Register the prompt of the start `generation`, shown with `phase`,
    /// and return where its answer arrives. It replaces any prompt waiting,
    /// whose receiver then closes. When a preset answer remains, the next
    /// one is logged at INFO as `answer <json> for <phase>` and delivered at
    /// once, whatever its kind: the waiting start judges it.
    pub fn ask(
        &self,
        kind: PromptKind,
        generation: u64,
        phase: Phase,
    ) -> oneshot::Receiver<Answered> {
        let (answer, receiver) = oneshot::channel();
        let preset = {
            let mut pending = self.lock();
            *pending = Some(Pending {
                kind,
                generation,
                answer,
            });
            self.presets.next()
        };
        if let Some(action) = preset {
            debug::log(
                Level::Info,
                &format!("answer {} for {}", action.to_json(), phase.as_str()),
            );
            self.deliver(action, Source::Preset);
        }
        receiver
    }

    /// Hand an answer to the prompt waiting. A page answer for
    /// the other kind of prompt is dropped and the prompt keeps waiting; a
    /// preset answer is delivered whatever its kind. A prompt whose start
    /// has stopped listening counts as none.
    pub fn deliver(&self, action: LifecycleAction, source: Source) -> Delivery {
        let mut waiting = self.lock();
        let Some(pending) = waiting.take() else {
            return Delivery::NoPrompt;
        };
        if pending.answer.is_closed() {
            return Delivery::NoPrompt;
        }
        if source == Source::Page && action.prompt_kind() != Some(pending.kind) {
            *waiting = Some(pending);
            return Delivery::OtherKind;
        }
        match pending.answer.send(Answered { action, source }) {
            Ok(()) => Delivery::Delivered,
            Err(_) => Delivery::NoPrompt,
        }
    }

    /// Drop the prompt waiting, if any: its start settles as superseded.
    pub fn drop_pending(&self) {
        *self.lock() = None;
    }

    /// The kind and start generation of the prompt waiting, if any.
    pub fn pending(&self) -> Option<(PromptKind, u64)> {
        self.lock()
            .as_ref()
            .filter(|p| !p.answer.is_closed())
            .map(|p| (p.kind, p.generation))
    }

    fn lock(&self) -> MutexGuard<'_, Option<Pending>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The preset answers in `text`: a JSON list of actions in the page's
/// format. Anything else gives the parser's error.
pub fn parse_answers(text: &str) -> Result<Vec<LifecycleAction>, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// The preset answers from `SHINYTAURI_ANSWERS`: read only by a binary in a
/// cargo output folder, and none when the variable is unset or empty.
pub fn preset_answers(
    env_value: Option<&str>,
    from_cargo_output: bool,
) -> Result<Vec<LifecycleAction>, String> {
    match env_value {
        Some(text) if from_cargo_output && !text.is_empty() => parse_answers(text),
        _ => Ok(Vec::new()),
    }
}

/// The `error` that ends a start whose preset answer does not fit the
/// prompt.
pub fn refused_answer_message(action: &LifecycleAction, phase: Phase) -> String {
    format!(
        "SHINYTAURI_ANSWERS: the answer {} does not fit {}",
        action.to_json(),
        phase.as_str()
    )
}

#[cfg(test)]
mod tests {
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
}
