use domain::NotificationLevel;
use futures::channel::oneshot;
use ui::prelude::*;

use crate::{
    panel::AssistantPanel,
    thread::{Compaction, Thread},
};

const KEEP_MESSAGES: usize = 4;
const AUTO_SHARE: usize = 70;
const CLOUD_TRANSCRIPT_CHARS: usize = 24_000;
const LOCAL_TRANSCRIPT_CHARS: usize = 9_000;
const SUMMARY_TOKENS: u32 = 700;
pub(crate) const LOCAL_FIXED_TOKENS: usize = 5_000;
pub(crate) const LOCAL_SCHEMA_CHARS: usize = 3_000;
pub(crate) const LOCAL_RESULT_CHARS: usize = 400;
const LOCAL_SKIPPED_TOOLS: [&str; 12] = [
    crate::tools::DIAGRAM_OPEN,
    crate::tools::DIAGRAM_FOCUS,
    crate::tools::DIAGRAM_ARRANGE,
    crate::tools::DIAGRAM_AREA,
    crate::tools::DIAGRAM_NOTE,
    crate::tools::DIAGRAM_CHANGE,
    crate::tools::IMPORT_FILE,
    crate::tools::EXPORT_RESULTS,
    crate::tools::OPEN_TOOL,
    crate::tools::SAVE_QUERY,
    crate::tools::SEARCH_HISTORY,
    crate::tools::DISCONNECT,
];

pub(crate) fn is_local(config: &ai::AiConfig) -> bool {
    config.provider == ai::Provider::Ollama
}

pub(crate) fn light_tools(specs: &mut Vec<ai::ToolSpec>) {
    specs.retain(|spec| !LOCAL_SKIPPED_TOOLS.contains(&spec.name.as_str()));
}

pub(crate) fn history_budget(config: &ai::AiConfig, fixed_tokens: usize, cloud: usize) -> usize {
    if is_local(config) {
        (ai::OLLAMA_MAX_CONTEXT * 2 / 3)
            .saturating_sub(fixed_tokens + config.max_output_tokens as usize)
            .max(2_000)
    } else {
        cloud
    }
}

pub(crate) struct Plan {
    pub cut: usize,
    pub messages: usize,
    prior: Option<String>,
    transcript: String,
    digest: String,
}

pub(crate) fn plan(
    thread: &Thread,
    upto: usize,
    budget: usize,
    force: bool,
    local: bool,
) -> Option<Plan> {
    let upto = upto.min(thread.messages.len());
    let start = thread.summarized(upto);
    let mut cut = upto.saturating_sub(KEEP_MESSAGES);
    while cut > start && thread.messages[cut].role != domain::ChatRole::User {
        cut -= 1;
    }
    if cut <= start {
        return None;
    }
    if !force {
        let used: usize = thread.messages[start..upto]
            .iter()
            .flat_map(|message| message.history.iter())
            .map(ai::estimate_message_tokens)
            .sum();
        if used * 100 <= budget * AUTO_SHARE {
            return None;
        }
    }
    let covered: Vec<ai::ChatMessage> = thread.messages[start..cut]
        .iter()
        .flat_map(|message| message.history.iter().cloned())
        .collect();
    if covered.is_empty() {
        return None;
    }
    let limit = if local {
        LOCAL_TRANSCRIPT_CHARS
    } else {
        CLOUD_TRANSCRIPT_CHARS
    };
    Some(Plan {
        cut,
        messages: cut - start,
        prior: thread
            .summary
            .as_ref()
            .filter(|summary| summary.covered == start && start > 0)
            .map(|summary| summary.text.to_string()),
        transcript: ai::transcript(&covered, limit),
        digest: ai::digest(&covered),
    })
}

pub(crate) fn summarize(config: &ai::AiConfig, plan: &Plan) -> oneshot::Receiver<String> {
    let mut input = String::new();
    if let Some(prior) = &plan.prior {
        input.push_str("Summary written earlier:\n");
        input.push_str(prior);
        input.push_str("\n\n");
    }
    input.push_str("Conversation to summarize:\n");
    input.push_str(&plan.transcript);
    let config = ai::AiConfig {
        max_output_tokens: SUMMARY_TOKENS,
        max_retries: 0,
        ..config.clone()
    };
    let prior = plan.prior.clone();
    let digest = plan.digest.clone();
    runtime::spawn_result(async move {
        let written = ai::complete_text(
            &config,
            ai::SUMMARY_PROMPT,
            vec![ai::ChatMessage::user(input)],
        )
        .await
        .ok()
        .map(|text| ai::strip_code_fence(text.trim()).trim().to_string())
        .filter(|text| !text.is_empty())
        .or(prior)
        .unwrap_or_default();
        [written, digest]
            .into_iter()
            .filter(|part| !part.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n")
    })
}

impl AssistantPanel {
    pub(crate) fn apply_summary(
        &mut self,
        thread_id: u32,
        cut: usize,
        text: String,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(thread) = self
            .threads
            .iter_mut()
            .find(|thread| thread.id == thread_id)
        else {
            return false;
        };
        if text.trim().is_empty() || cut > thread.messages.len() {
            return false;
        }
        thread.summary = Some(Compaction {
            text: text.into(),
            covered: cut,
            at: session::now_unix(),
        });
        if self
            .active_thread()
            .is_some_and(|active| active.id == thread_id)
        {
            self.reset_list();
            if reveal {
                self.glide = None;
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: cut,
                    offset_in_item: px(0.),
                });
            } else {
                self.scroll_to_end();
            }
        }
        self.persist(thread_id, cx);
        cx.notify();
        true
    }

    pub(crate) fn compact_now(&mut self, cx: &mut Context<Self>) {
        let Some(thread) = self.active_thread() else {
            return;
        };
        let thread_id = thread.id;
        let busy = self.runs.iter().any(|run| run.thread == thread_id)
            || self.compact_tasks.contains_key(&thread_id);
        let temperature = settings::Settings::get(cx).assistant.temperature;
        let config = settings::AiStore::global(cx)
            .and_then(|store| store.read(cx).chat_config(temperature).ok());
        let (Some(config), false) = (config, busy) else {
            return;
        };
        let Some(plan) = plan(thread, thread.messages.len(), 0, true, is_local(&config)) else {
            session::notify(
                cx,
                NotificationLevel::Info,
                t("Nothing to compact yet"),
                t("Cryo AI keeps the last two exchanges as they are; this chat has nothing older."),
            );
            return;
        };
        let receiver = summarize(&config, &plan);
        let (cut, count) = (plan.cut, plan.messages);
        let task = cx.spawn(async move |this, cx| {
            let text = receiver.await.unwrap_or_default();
            this.update(cx, |this, cx| {
                this.compact_tasks.remove(&thread_id);
                this.summary_open = true;
                if this.apply_summary(thread_id, cut, text, true, cx) {
                    session::notify(
                        cx,
                        NotificationLevel::Success,
                        t("Chat compacted"),
                        ui::tf("{} earlier messages are now a summary.", &[&count]),
                    );
                } else {
                    session::notify(
                        cx,
                        NotificationLevel::Warning,
                        t("The chat could not be compacted"),
                        t("The model did not return a summary. Nothing changed."),
                    );
                }
            })
            .ok();
        });
        self.compact_tasks.insert(thread_id, task);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use domain::ChatRole;

    use super::*;
    use crate::thread::{Message, Part};

    fn exchange(thread: &mut Thread, id: u32, question: &str, answer: &str) {
        let mut user = Message::new(id, ChatRole::User, vec![Part::text(question.into())]);
        user.history.push(ai::ChatMessage::user(question));
        let mut reply = Message::new(id + 1, ChatRole::Assistant, vec![Part::text(answer.into())]);
        reply.history.push(ai::ChatMessage::assistant(answer));
        thread.messages.push(user);
        thread.messages.push(reply);
    }

    fn chat(exchanges: u32) -> Thread {
        let mut thread = Thread::empty(1, None);
        for index in 0..exchanges {
            exchange(
                &mut thread,
                index * 2 + 10,
                &format!("question {index} {}", "x".repeat(400)),
                &format!("answer {index}"),
            );
        }
        thread
    }

    #[test]
    fn the_last_two_exchanges_are_never_summarized() {
        let thread = chat(2);
        assert!(plan(&thread, 4, 0, true, false).is_none());
        let thread = chat(5);
        let found = plan(&thread, 10, 0, true, false).expect("plan");
        assert_eq!((found.cut, found.messages), (6, 6));
        assert!(found.transcript.starts_with("User: question 0"));
        assert!(found.transcript.ends_with("Assistant: answer 2"));
        assert!(thread.messages[found.cut].role == ChatRole::User);
    }

    #[test]
    fn chats_are_compacted_only_when_they_fill_the_budget() {
        let thread = chat(6);
        assert!(plan(&thread, 12, 100_000, false, false).is_none());
        assert!(plan(&thread, 12, 600, false, false).is_some());
    }

    #[test]
    fn a_second_pass_builds_on_the_first_summary() {
        let mut thread = chat(8);
        thread.summary = Some(Compaction {
            text: "Goal: count orders".into(),
            covered: 6,
            at: 0,
        });
        assert_eq!(thread.history_before(16).len(), 10);
        let next = plan(&thread, 16, 0, true, true).expect("plan");
        assert_eq!((next.cut, next.messages), (12, 6));
        assert_eq!(next.prior.as_deref(), Some("Goal: count orders"));
        assert!(next.transcript.starts_with("User: question 3"));
        thread.summary.as_mut().unwrap().covered = 12;
        assert!(plan(&thread, 16, 0, true, true).is_none());
    }

    #[test]
    fn local_models_get_fewer_tools_and_a_smaller_history() {
        let local = ai::AiConfig {
            provider: ai::Provider::Ollama,
            ..ai::AiConfig::default()
        };
        let cloud = ai::AiConfig {
            provider: ai::Provider::Anthropic,
            ..ai::AiConfig::default()
        };
        assert_eq!(history_budget(&cloud, 5_000, 48_000), 48_000);
        let budget = history_budget(&local, 5_000, 48_000);
        assert!((8_000..16_000).contains(&budget), "{budget}");
        let mut specs = vec![
            ai::ToolSpec::new("run_query", "", serde_json::json!({})),
            ai::ToolSpec::new(crate::tools::DIAGRAM_OPEN, "", serde_json::json!({})),
            ai::ToolSpec::new(crate::tools::SAVE_QUERY, "", serde_json::json!({})),
        ];
        light_tools(&mut specs);
        assert_eq!(specs.len(), 1);
    }
}
