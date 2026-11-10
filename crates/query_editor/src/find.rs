use std::{ops::Range, rc::Rc};

use actions::editor::{FindNext, FindPrevious};
use gpui::{KeyDownEvent, Subscription};
use ui::{TextInputEvent, prelude::*};

use crate::{QueryItem, document::find_all};

pub(crate) struct FindState {
    pub query: Entity<TextInput>,
    pub replacement: Entity<TextInput>,
    pub replacing: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub matches: Rc<[Range<usize>]>,
    pub current: Option<usize>,
    _subscriptions: [Subscription; 2],
}

pub(crate) fn replace_matches(text: &str, matches: &[Range<usize>], replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for found in matches {
        out.push_str(&text[last..found.start]);
        out.push_str(replacement);
        last = found.end;
    }
    out.push_str(&text[last..]);
    out
}

impl QueryItem {
    pub(crate) fn open_find(
        &mut self,
        replacing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seed = self
            .document
            .selected_text()
            .filter(|text| !text.is_empty() && !text.contains('\n'))
            .map(str::to_string);
        if self.find.is_none() {
            let query = cx.new(|cx| TextInput::new(cx).compact().placeholder(t("Find")));
            let replacement =
                cx.new(|cx| TextInput::new(cx).compact().placeholder(t("Replace with")));
            let subscriptions = [
                cx.subscribe(&query, |item, _, event: &TextInputEvent, cx| match event {
                    TextInputEvent::Changed => item.refresh_find(true, cx),
                    TextInputEvent::Submitted => item.find_step(true, cx),
                }),
                cx.subscribe(&replacement, |item, _, event: &TextInputEvent, cx| {
                    if matches!(event, TextInputEvent::Submitted) {
                        item.replace_current(cx);
                    }
                }),
            ];
            self.find = Some(FindState {
                query,
                replacement,
                replacing,
                case_sensitive: false,
                whole_word: false,
                matches: Rc::from([]),
                current: None,
                _subscriptions: subscriptions,
            });
        }
        let Some(find) = self.find.as_mut() else {
            return;
        };
        find.replacing |= replacing;
        let query = find.query.clone();
        if let Some(seed) = seed {
            query.update(cx, |input, cx| input.set_text(seed, cx));
        }
        query.read(cx).focus(window);
        self.completion = None;
        self.refresh_find(false, cx);
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            window.focus(&self.focus_handle);
            cx.notify();
        }
    }

    pub(crate) fn refresh_find(&mut self, jump: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        let needle = find.query.read(cx).text().to_string();
        let matches = find_all(
            &self.document.doc.text,
            &needle,
            find.case_sensitive,
            find.whole_word,
        );
        let offset = self
            .document
            .selected_range()
            .map_or_else(|| self.document.cursor_offset(), |range| range.start);
        find.current = matches
            .iter()
            .position(|found| found.start >= offset)
            .or((!matches.is_empty()).then_some(0));
        find.matches = matches.into();
        if jump && let Some(index) = find.current {
            self.reveal_match(index, cx);
        }
        cx.notify();
    }

    fn reveal_match(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(found) = self
            .find
            .as_mut()
            .and_then(|find| {
                find.current = Some(index);
                find.matches.get(index)
            })
            .cloned()
        else {
            return;
        };
        let start = self.document.cursor_at(found.start);
        let end = self.document.cursor_at(found.end);
        self.document.clear_extra();
        self.document.select(start, end);
        self.history.moved(&self.document);
        self.completion = None;
        self.clear_ghost();
        self.scroll_to_cursor();
        cx.notify();
    }

    pub(crate) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        let matches = find.matches.clone();
        if matches.is_empty() {
            return;
        }
        let selected = self.document.selected_range();
        let cursor = self.document.cursor_offset();
        let index = if forward {
            let from = selected.map_or(cursor, |range| range.end);
            matches
                .iter()
                .position(|found| found.start >= from)
                .unwrap_or(0)
        } else {
            let from = selected.map_or(cursor, |range| range.start);
            matches
                .iter()
                .rposition(|found| found.end <= from)
                .unwrap_or(matches.len() - 1)
        };
        self.reveal_match(index, cx);
    }

    pub(crate) fn replace_current(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        let replacement = find.replacement.read(cx).text().to_string();
        let selected = self.document.selected_range();
        let target = find
            .current
            .and_then(|index| find.matches.get(index))
            .filter(|found| selected.as_ref() == Some(*found))
            .cloned();
        match target {
            Some(found) => {
                self.document.replace(found, &replacement);
                self.edited(cx);
                self.find_step(true, cx);
            }
            None => self.find_step(true, cx),
        }
    }

    pub(crate) fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_ref() else {
            return;
        };
        if find.matches.is_empty() {
            return;
        }
        let replacement = find.replacement.read(cx).text().to_string();
        let cursor = self.document.cursor;
        let text = replace_matches(&self.document.doc.text, &find.matches, &replacement);
        self.document.set_text(text);
        self.document.cursor = self.document.clamp(cursor);
        self.edited(cx);
    }

    fn find_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let handled = match keystroke.key.as_str() {
            "escape" => {
                self.close_find(window, cx);
                true
            }
            "enter" if keystroke.modifiers.shift => {
                self.find_step(false, cx);
                true
            }
            "f3" => {
                self.find_step(!keystroke.modifiers.shift, cx);
                true
            }
            "h" if keystroke.modifiers.secondary() => {
                if let Some(find) = self.find.as_mut() {
                    find.replacing = true;
                    find.replacement.read(cx).focus(window);
                }
                cx.notify();
                true
            }
            "f" if keystroke.modifiers.secondary() => {
                if let Some(find) = self.find.as_ref() {
                    find.query.read(cx).focus(window);
                }
                true
            }
            "tab" => match self.find.as_ref().filter(|find| find.replacing) {
                Some(find) => {
                    if find.query.read(cx).is_focused(window) {
                        find.replacement.read(cx).focus(window);
                    } else {
                        find.query.read(cx).focus(window);
                    }
                    true
                }
                None => false,
            },
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    pub(crate) fn render_find(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let find = self.find.as_ref()?;
        let colors = cx.theme().colors;
        let total = find.matches.len();
        let has_query = !find.query.read(cx).is_empty();
        let (count, count_color) = match (find.current, total) {
            (_, 0) if has_query => (String::from(t("No results")), Color::Danger),
            (_, 0) => (String::new(), Color::Muted),
            (Some(index), _) => (ui::tf("{} of {}", &[&(index + 1), &total]), Color::Muted),
            (None, _) => (total.to_string(), Color::Muted),
        };
        let toggle = |id: &'static str, label: &'static str, tip: &'static str, on: bool| {
            Button::new(id, label)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Ghost)
                .selected(on)
                .tooltip(tip)
        };
        let search = h_flex()
            .gap_1()
            .child(
                div()
                    .w(rems_from_px(260.))
                    .flex_none()
                    .child(find.query.clone()),
            )
            .child(
                div().w(rems_from_px(84.)).flex_none().px_1().child(
                    Label::new(count)
                        .size(LabelSize::XSmall)
                        .color(count_color)
                        .truncate(),
                ),
            )
            .child(
                toggle("find-case", "Aa", t("Match case"), find.case_sensitive).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(find) = this.find.as_mut() {
                            find.case_sensitive = !find.case_sensitive;
                        }
                        this.refresh_find(false, cx);
                    }),
                ),
            )
            .child(
                toggle("find-word", "ab", t("Whole word"), find.whole_word).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(find) = this.find.as_mut() {
                            find.whole_word = !find.whole_word;
                        }
                        this.refresh_find(false, cx);
                    },
                )),
            )
            .child(
                IconButton::new("find-previous", IconName::ChevronUp)
                    .size(ButtonSize::Compact)
                    .disabled(total == 0)
                    .tooltip_with_action(t("Previous match"), &FindPrevious, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))),
            )
            .child(
                IconButton::new("find-next", IconName::ChevronDown)
                    .size(ButtonSize::Compact)
                    .disabled(total == 0)
                    .tooltip_with_action(t("Next match"), &FindNext, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))),
            )
            .child(
                IconButton::new("find-replace-toggle", IconName::Pencil)
                    .size(ButtonSize::Compact)
                    .selected(find.replacing)
                    .tooltip(t("Replace"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(find) = this.find.as_mut() {
                            find.replacing = !find.replacing;
                        }
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                IconButton::new("find-close", IconName::Close)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Close"))
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            );
        let replace = find.replacing.then(|| {
            h_flex()
                .gap_1()
                .child(
                    div()
                        .w(rems_from_px(260.))
                        .flex_none()
                        .child(find.replacement.clone()),
                )
                .child(
                    Button::new("find-replace-one", t("Replace"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Outlined)
                        .disabled(total == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.replace_current(cx))),
                )
                .child(
                    Button::new("find-replace-all", t("Replace all"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Outlined)
                        .disabled(total == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                )
        });
        Some(
            v_flex()
                .id("query-find")
                .key_context("QueryFind")
                .w_full()
                .flex_none()
                .px_2()
                .py_1()
                .gap_1()
                .border_b_1()
                .border_color(colors.border_variant)
                .bg(ui::chrome_background(cx))
                .capture_key_down(cx.listener(Self::find_key))
                .child(search)
                .children(replace),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_respect_case_and_word_options() {
        let text = "SELECT name, Name, username FROM names";
        assert_eq!(find_all(text, "name", false, false).len(), 4);
        assert_eq!(find_all(text, "name", true, false).len(), 3);
        assert_eq!(find_all(text, "name", false, true), vec![7..11, 13..17]);
        assert!(find_all(text, "", false, false).is_empty());
        assert_eq!(find_all("aaaa", "aa", true, false), vec![0..2, 2..4]);
        assert_eq!(find_all("año AÑO", "año", false, false).len(), 2);
    }

    #[test]
    fn replacing_rewrites_every_match() {
        let text = "a.id = b.id";
        let matches = find_all(text, "id", true, false);
        assert_eq!(replace_matches(text, &matches, "key"), "a.key = b.key");
        assert_eq!(replace_matches(text, &[], "key"), text);
    }
}
