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
#[path = "unit_tests/prompt.rs"]
mod tests;
