use std::ops::Range;

use gpui::{KeyDownEvent, relative};
use session::Session;
use ui::prelude::*;

use crate::{
    context::{ContextKind, queryable_objects},
    panel::AssistantPanel,
};

const CANDIDATE_LIMIT: usize = 8;
const CATALOG_SCAN: usize = 5_000;

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Mention {
    range: Range<usize>,
    candidates: Vec<SharedString>,
    selected: usize,
}

pub(crate) fn mention_at(text: &str, cursor: usize) -> Option<(Range<usize>, &str)> {
    let cursor = cursor.min(text.len());
    if !text.is_char_boundary(cursor) {
        return None;
    }
    let before = &text[..cursor];
    let at = before.rfind('@')?;
    let query = &before[at + 1..];
    if query
        .chars()
        .any(|c| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '-' | '$')))
    {
        return None;
    }
    let preceded = before[..at]
        .chars()
        .next_back()
        .is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\''));
    preceded.then_some((at..cursor, query))
}

pub(crate) fn rank(names: &[SharedString], query: &str) -> Vec<SharedString> {
    let query = query.to_lowercase();
    let mut scored: Vec<(u8, usize, &SharedString)> = names
        .iter()
        .filter_map(|name| {
            let lower = name.to_lowercase();
            let short = lower.rsplit('.').next().unwrap_or(&lower);
            let score = if query.is_empty() || short.starts_with(&query) {
                0
            } else if lower.starts_with(&query) {
                1
            } else if lower.contains(&query) {
                2
            } else {
                return None;
            };
            Some((score, name.len(), name))
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(b.2)));
    scored
        .into_iter()
        .take(CANDIDATE_LIMIT)
        .map(|(_, _, name)| name.clone())
        .collect()
}

impl AssistantPanel {
    pub(crate) fn update_mention(&mut self, cx: &mut Context<Self>) {
        let input = self.composer.read(cx);
        let found = mention_at(input.text(), input.cursor())
            .map(|(range, query)| (range, query.to_string()));
        let next = found.and_then(|(range, query)| {
            let session = Session::global(cx).read(cx);
            let connection = self
                .sql_connection()
                .and_then(|id| session.connection(id))?;
            let names = queryable_objects(connection, CATALOG_SCAN);
            let candidates = rank(&names, &query);
            (!candidates.is_empty()).then_some(Mention {
                range,
                candidates,
                selected: 0,
            })
        });
        let next = match (next, self.mention.as_ref()) {
            (Some(mut next), Some(current)) if next.candidates == current.candidates => {
                next.selected = current.selected;
                Some(next)
            }
            (next, _) => next,
        };
        if next != self.mention {
            self.mention = next;
            cx.notify();
        }
    }

    pub(crate) fn mention_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mention) = self.mention.as_mut() else {
            return;
        };
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.shift {
            return;
        }
        let count = mention.candidates.len();
        match event.keystroke.key.as_str() {
            "down" => mention.selected = (mention.selected + 1) % count,
            "up" => mention.selected = (mention.selected + count - 1) % count,
            "enter" | "tab" => {
                let selected = mention.selected;
                self.accept_mention(selected, window, cx);
            }
            "escape" => self.mention = None,
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn accept_mention(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mention) = self.mention.take() else {
            return;
        };
        let Some(name) = mention.candidates.get(index).cloned() else {
            return;
        };
        let range = mention.range;
        self.composer.update(cx, |input, cx| {
            let following_space = input.text()[range.end..].starts_with(' ');
            let text = if following_space {
                format!("@{name}")
            } else {
                format!("@{name} ")
            };
            input.replace_range(range, &text, cx);
        });
        if !self.context.contains(ContextKind::Table, &name) {
            self.context.add(ContextKind::Table, name);
        }
        self.mention = None;
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn render_mention(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mention = self.mention.as_ref()?;
        let colors = cx.theme().colors;
        let rows = mention.candidates.iter().enumerate().map(|(ix, name)| {
            let selected = ix == mention.selected;
            h_flex()
                .id(("assistant-mention", ix))
                .w_full()
                .h(ui::menu_row_height(cx))
                .px_2()
                .gap_2()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |this| this.bg(colors.element_selected))
                .hover(|this| this.bg(colors.element_hover))
                .child(
                    Icon::new(IconName::Table2)
                        .size(IconSize::Small)
                        .color(Color::Muted),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(name.clone())
                            .size(LabelSize::Small)
                            .mono()
                            .truncate(),
                    ),
                )
                .when(selected, |this| {
                    this.child(
                        Label::new(t("Enter"))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                    )
                })
                .on_click(
                    cx.listener(move |this, _, window, cx| this.accept_mention(ix, window, cx)),
                )
        });
        Some(
            v_flex()
                .id("assistant-mentions")
                .absolute()
                .left_0()
                .right_0()
                .bottom(relative(1.))
                .mb_1()
                .p_1()
                .gap_0p5()
                .rounded(px(10.))
                .elevation_3(cx)
                .occlude()
                .child(
                    div().px_2().pt_0p5().pb_1().child(
                        Label::new(t("Tables"))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                    ),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_start_after_whitespace() {
        assert_eq!(mention_at("show @cus", 9), Some((5..9, "cus")));
        assert_eq!(mention_at("@", 1), Some((0..1, "")));
        assert_eq!(mention_at("mail me@host", 12), None);
        assert_eq!(mention_at("@cus tomers", 11), None);
        assert_eq!(
            mention_at("rows of @public.orders", 22),
            Some((8..22, "public.orders"))
        );
    }

    #[test]
    fn prefix_matches_rank_first() {
        let names: Vec<SharedString> = ["order_items", "public.orders", "customers", "big_orders"]
            .into_iter()
            .map(SharedString::from)
            .collect();
        assert_eq!(
            rank(&names, "ord"),
            vec![
                SharedString::from("order_items"),
                SharedString::from("public.orders"),
                SharedString::from("big_orders"),
            ]
        );
        assert!(rank(&names, "zzz").is_empty());
    }
}
