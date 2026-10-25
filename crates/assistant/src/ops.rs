use domain::NotificationLevel;
use gpui::{ClipboardItem, PathPromptOptions};
use ui::prelude::*;

use crate::{
    context::ContextKind,
    panel::{AssistantPanel, Rename},
    thread::{Feedback, Part, Thread},
};

pub(crate) fn copy(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

impl AssistantPanel {
    pub(crate) fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reuse = self
            .active_thread()
            .is_some_and(|thread| thread.messages.is_empty());
        if !reuse {
            let id = self.next_id();
            let connection = self.snapshot.connection.as_ref().map(|(id, _)| *id);
            self.threads.insert(0, Thread::empty(id, connection));
            self.active = 0;
            self.reset_list();
        }
        self.renaming = None;
        self.context.clear();
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn select_thread(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(index) = self.thread_index(id) else {
            return;
        };
        if index == self.active {
            return;
        }
        self.active = index;
        self.reset_list();
        self.scroll_to_end();
        cx.notify();
    }

    pub(crate) fn delete_thread(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(index) = self.thread_index(id) else {
            return;
        };
        if self.run.as_ref().is_some_and(|run| run.thread == id) {
            self.run = None;
        }
        let removed = self.threads.remove(index);
        if self.threads.is_empty() {
            let next = self.next_id();
            self.threads.push(Thread::empty(next, removed.connection));
        }
        if index < self.active || self.active >= self.threads.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.reset_list();
        session::notify(cx, NotificationLevel::Info, "Chat deleted", removed.title);
        cx.notify();
    }

    pub(crate) fn toggle_pin(&mut self, id: u32, cx: &mut Context<Self>) {
        if let Some(thread) = self.threads.iter_mut().find(|thread| thread.id == id) {
            thread.pinned = !thread.pinned;
            cx.notify();
        }
    }

    pub(crate) fn start_rename(&mut self, id: u32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self
            .threads
            .iter()
            .find(|thread| thread.id == id)
            .map(|thread| thread.title.to_string())
        else {
            return;
        };
        let input = cx.new(|cx| TextInput::new(cx).with_text(title).compact());
        let subscription = cx.subscribe(&input, |this, _, event: &TextInputEvent, cx| {
            if let TextInputEvent::Submitted = event {
                this.commit_rename(cx);
            }
        });
        input.read(cx).focus(window);
        self.renaming = Some(Rename {
            thread: id,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    pub(crate) fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(rename) = self.renaming.take() else {
            return;
        };
        let title = rename.input.read(cx).text().trim().to_string();
        if !title.is_empty()
            && let Some(thread) = self
                .threads
                .iter_mut()
                .find(|thread| thread.id == rename.thread)
        {
            thread.title = SharedString::from(title);
        }
        cx.notify();
    }

    pub(crate) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.renaming.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn delete_message(&mut self, message_id: u32, cx: &mut Context<Self>) {
        if self
            .run
            .as_ref()
            .is_some_and(|run| run.message == message_id)
        {
            self.run = None;
        }
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let Some(index) = thread.message_index(message_id) else {
            return;
        };
        thread.messages.remove(index);
        self.list.splice(index..index + 1, 0);
        cx.notify();
    }

    pub(crate) fn set_feedback(
        &mut self,
        message_id: u32,
        feedback: Feedback,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let thread_id = thread.id;
        let Some(message) = thread.message_mut(message_id) else {
            return;
        };
        message.feedback = (message.feedback != Some(feedback)).then_some(feedback);
        self.remeasure(thread_id, message_id, false);
        cx.notify();
    }

    pub(crate) fn toggle_part(&mut self, message_id: u32, part: usize, cx: &mut Context<Self>) {
        let Some(thread) = self.threads.get_mut(self.active) else {
            return;
        };
        let thread_id = thread.id;
        let Some(target) = thread
            .message_mut(message_id)
            .and_then(|message| message.parts.get_mut(part))
        else {
            return;
        };
        match target {
            Part::Thinking(thinking) => thinking.expanded = !thinking.expanded,
            Part::Tool(tool) => tool.expanded = !tool.expanded,
            _ => return,
        }
        self.remeasure(thread_id, message_id, false);
        cx.notify();
    }

    pub(crate) fn attach_files(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from("Attach")),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            this.update(cx, |this, cx| {
                for path in paths {
                    let name = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    this.context
                        .add(ContextKind::File, SharedString::from(name));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_tool(&mut self, name: &'static str, cx: &mut Context<Self>) {
        if !self.enabled_tools.remove(name) {
            self.enabled_tools.insert(name);
        }
        cx.notify();
    }

    pub(crate) fn set_model(&mut self, model: SharedString, cx: &mut Context<Self>) {
        if self.model != model {
            self.model = model;
            cx.notify();
        }
    }
}
