use ai::FeedbackNote;
use domain::ChatRole;
use gpui::{
    DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Subscription, WeakEntity,
    point,
};
use serde::{Deserialize, Serialize};
use session::storage::Storage;
use ui::{TextInput, TextInputEvent, prelude::*};

use crate::{panel::AssistantPanel, thread::Feedback};

const KEEP: usize = 60;
const PROMPT_NOTES: usize = 8;
const QUESTION_CHARS: usize = 400;
const ANSWER_CHARS: usize = 400;

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(crate) struct FeedbackEntry {
    pub thread: String,
    pub message: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    pub liked: bool,
    pub question: String,
    pub answer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub at: i64,
}

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct FeedbackMemory {
    pub entries: Vec<FeedbackEntry>,
}

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

impl FeedbackMemory {
    pub fn load(storage: &Storage) -> Self {
        let loaded = storage.load_ai_feedback::<Self>();
        if let Some(issue) = loaded.issue {
            eprintln!("cryo: {issue}");
        }
        loaded.value
    }

    pub fn save(&self, storage: &Storage) {
        if let Err(error) = storage.save_ai_feedback(self) {
            eprintln!("cryo: failed to save AI feedback: {error}");
        }
    }

    fn position(&self, thread: &str, message: u32) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.thread == thread && entry.message == message)
    }

    pub fn record(&mut self, entry: FeedbackEntry) {
        let reason = self
            .position(&entry.thread, entry.message)
            .map(|ix| self.entries.remove(ix))
            .filter(|previous| previous.liked == entry.liked)
            .and_then(|previous| previous.reason);
        self.entries.push(FeedbackEntry {
            reason: entry.reason.or(reason),
            ..entry
        });
        if self.entries.len() > KEEP {
            let extra = self.entries.len() - KEEP;
            self.entries.drain(..extra);
        }
    }

    pub fn remove(&mut self, thread: &str, message: u32) -> bool {
        match self.position(thread, message) {
            Some(ix) => {
                self.entries.remove(ix);
                true
            }
            None => false,
        }
    }

    pub fn set_reason(&mut self, thread: &str, message: u32, reason: String) -> bool {
        let reason = reason.trim().to_string();
        match self.position(thread, message) {
            Some(ix) => {
                self.entries[ix].reason = (!reason.is_empty()).then_some(reason);
                true
            }
            None => false,
        }
    }

    pub fn notes(&self, connection: Option<&str>) -> Vec<FeedbackNote> {
        let mut ranked: Vec<(u8, &FeedbackEntry)> = self
            .entries
            .iter()
            .map(|entry| {
                let same = connection.is_some() && entry.connection.as_deref() == connection;
                let reasoned = !entry.liked && entry.reason.is_some();
                let score = u8::from(same) * 4 + u8::from(reasoned) * 2 + u8::from(!entry.liked);
                (score, entry)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.at.cmp(&a.1.at)));
        ranked
            .into_iter()
            .take(PROMPT_NOTES)
            .map(|(_, entry)| FeedbackNote {
                liked: entry.liked,
                question: entry.question.clone(),
                answer: entry.answer.clone(),
                reason: entry.reason.clone(),
            })
            .collect()
    }
}

impl AssistantPanel {
    pub(crate) fn remember_feedback(&mut self, message_id: u32, cx: &App) {
        let Some(thread) = self.threads.get(self.active) else {
            return;
        };
        let Some(index) = thread.message_index(message_id) else {
            return;
        };
        let message = &thread.messages[index];
        let key = thread.key.clone();
        let Some(feedback) = message.feedback else {
            if self.feedback.remove(&key, message_id) {
                self.feedback.save(&self.storage);
            }
            return;
        };
        let question = thread.messages[..index]
            .iter()
            .rev()
            .find(|message| message.role == ChatRole::User)
            .map(|message| message.plain_text())
            .unwrap_or_default();
        let connection = thread
            .connection
            .and_then(|id| session::Session::global(cx).read(cx).connection(id))
            .map(|connection| connection.name.to_string());
        self.feedback.record(FeedbackEntry {
            thread: key,
            message: message_id,
            connection,
            liked: feedback == Feedback::Up,
            question: clip(&question, QUESTION_CHARS),
            answer: clip(&message.plain_text(), ANSWER_CHARS),
            reason: None,
            at: session::now_unix(),
        });
        self.feedback.save(&self.storage);
    }

    pub(crate) fn message_feedback(&self, message_id: u32) -> Option<Feedback> {
        let thread = self.threads.get(self.active)?;
        let index = thread.message_index(message_id)?;
        thread.messages[index].feedback
    }

    pub(crate) fn feedback_notes(&self, connection: Option<&str>) -> Vec<FeedbackNote> {
        self.feedback.notes(connection)
    }

    pub(crate) fn save_feedback_reason(&mut self, message_id: u32, reason: String) {
        let Some(thread) = self.threads.get(self.active) else {
            return;
        };
        if self.feedback.set_reason(&thread.key, message_id, reason) {
            self.feedback.save(&self.storage);
        }
    }

    pub(crate) fn ask_feedback_reason(
        &mut self,
        message_id: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = cx.entity().downgrade();
        let prompt = cx.new(|cx| FeedbackPrompt::new(panel, message_id, cx));
        let position = window.mouse_position() + point(px(-300.), px(12.));
        ui::show_overlay(prompt, position, Corner::TopLeft, window, cx);
    }
}

pub(crate) struct FeedbackPrompt {
    panel: WeakEntity<AssistantPanel>,
    message: u32,
    input: Entity<TextInput>,
    _subscription: Subscription,
}

impl EventEmitter<DismissEvent> for FeedbackPrompt {}

impl Focusable for FeedbackPrompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl FeedbackPrompt {
    fn new(panel: WeakEntity<AssistantPanel>, message: u32, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder(t("e.g. show the SQL first, use CTEs, answer in Spanish"))
                .compact()
        });
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if *event == TextInputEvent::Submitted {
                this.save(cx);
            }
        });
        Self {
            panel,
            message,
            input,
            _subscription: subscription,
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let reason = self.input.read(cx).text().to_string();
        let message = self.message;
        self.panel
            .update(cx, |panel, _| panel.save_feedback_reason(message, reason))
            .ok();
        cx.emit(DismissEvent);
    }
}

impl Render for FeedbackPrompt {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("assistant-feedback")
            .occlude()
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(t("What should Cryo AI do differently?"))
                    .width(px(340.))
                    .child(
                        v_flex().gap_2().child(self.input.clone()).child(
                            h_flex()
                                .justify_between()
                                .child(
                                    Label::new(t("Optional · used as guidance in future answers"))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                )
                                .child(
                                    Button::new("assistant-feedback-save", t("Save"))
                                        .size(ButtonSize::Compact)
                                        .style(ButtonStyle::Filled)
                                        .on_click(cx.listener(|this, _, _, cx| this.save(cx))),
                                ),
                        ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(message: u32, liked: bool, connection: &str, at: i64) -> FeedbackEntry {
        FeedbackEntry {
            thread: String::from("t"),
            message,
            connection: Some(connection.to_string()),
            liked,
            question: format!("q{message}"),
            answer: format!("a{message}"),
            reason: None,
            at,
        }
    }

    #[test]
    fn same_connection_and_reasons_rank_first() {
        let mut memory = FeedbackMemory::default();
        memory.record(entry(1, true, "other", 1));
        memory.record(entry(2, false, "shop", 2));
        memory.record(entry(3, false, "other", 3));
        memory.set_reason("t", 3, String::from("too long"));
        memory.record(entry(4, true, "shop", 4));
        let notes = memory.notes(Some("shop"));
        assert_eq!(notes[0].question, "q2");
        assert_eq!(notes[1].question, "q4");
        assert_eq!(notes[2].question, "q3");
        assert_eq!(notes[2].reason.as_deref(), Some("too long"));
    }

    #[test]
    fn re_rating_keeps_the_reason_and_unrating_forgets() {
        let mut memory = FeedbackMemory::default();
        memory.record(entry(1, false, "shop", 1));
        memory.set_reason("t", 1, String::from("wrong table"));
        memory.record(entry(1, false, "shop", 2));
        assert_eq!(memory.entries.len(), 1);
        assert_eq!(memory.entries[0].reason.as_deref(), Some("wrong table"));
        memory.record(entry(1, true, "shop", 3));
        assert_eq!(memory.entries[0].reason, None);
        assert!(memory.remove("t", 1));
        assert!(memory.entries.is_empty());
    }
}
