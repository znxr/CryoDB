use std::ops::Range;

use gpui::uniform_list;
use ui::prelude::*;

use crate::{
    ops::copy,
    panel::{AssistantPanel, SIDEBAR_WIDTH, ellipsis},
};

fn row_height(cx: &App) -> Rems {
    ui::density_rems(30., 26., cx)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SidebarRow {
    Header(&'static str),
    Thread(usize),
}

impl AssistantPanel {
    fn group_of(&self, ix: usize, now: i64) -> usize {
        match self.threads.get(ix) {
            Some(thread) if thread.pinned => 0,
            Some(thread) if thread.is_today(now) => 1,
            _ => 2,
        }
    }

    pub(crate) fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let query = self.search_query.as_str();
        let now = session::now_unix();
        let matches: Vec<usize> = self
            .threads
            .iter()
            .enumerate()
            .filter(|(_, thread)| query.is_empty() || thread.title.to_lowercase().contains(query))
            .map(|(ix, _)| ix)
            .collect();
        let mut rows = Vec::with_capacity(matches.len() + 3);
        for (group, label) in [t("Pinned"), t("Today"), t("Earlier")]
            .into_iter()
            .enumerate()
        {
            let members: Vec<usize> = matches
                .iter()
                .copied()
                .filter(|ix| self.group_of(*ix, now) == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            rows.push(SidebarRow::Header(label));
            rows.extend(members.into_iter().map(SidebarRow::Thread));
        }
        rows
    }

    fn render_sidebar_rows(
        &self,
        rows: &[SidebarRow],
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let active = self.active_thread().map(|thread| thread.id);
        let now = session::now_unix();
        rows.get(range.clone())
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(offset, row)| {
                let row_ix = range.start + offset;
                match *row {
                    SidebarRow::Header(label) => h_flex()
                        .w_full()
                        .h(row_height(cx))
                        .px_3()
                        .items_end()
                        .pb_1()
                        .child(
                            Label::new(label)
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder)
                                .medium(),
                        )
                        .into_any_element(),
                    SidebarRow::Thread(ix) => {
                        let Some(thread) = self.threads.get(ix) else {
                            return div().w_full().h(row_height(cx)).into_any_element();
                        };
                        let id = thread.id;
                        if let Some(rename) =
                            self.renaming.as_ref().filter(|rename| rename.thread == id)
                        {
                            return h_flex()
                                .w_full()
                                .h(row_height(cx))
                                .px_2()
                                .child(div().flex_1().min_w_0().child(rename.input.clone()))
                                .into_any_element();
                        }
                        let selected = Some(id) == active;
                        let generating = self.run.as_ref().is_some_and(|run| run.thread == id);
                        let click = weak.clone();
                        let menu_weak = weak.clone();
                        let pinned = thread.pinned;
                        let title = thread.title.clone();
                        let row = h_flex()
                            .id(("assistant-sidebar-row", row_ix))
                            .h(row_height(cx))
                            .w_full()
                            .px_2()
                            .gap_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(selected, |this| this.bg(colors.element_selected))
                            .when(!selected, |this| {
                                this.hover(|style| style.bg(colors.element_hover))
                            })
                            .child(if generating {
                                Spinner::new()
                                    .id(("assistant-sidebar-spinner", row_ix))
                                    .size(IconSize::XSmall)
                                    .into_any_element()
                            } else {
                                Icon::new(if pinned {
                                    IconName::Pin
                                } else {
                                    IconName::MessageSquare
                                })
                                .size(IconSize::XSmall)
                                .color(if selected {
                                    Color::Accent
                                } else {
                                    Color::Muted
                                })
                                .into_any_element()
                            })
                            .child(
                                ellipsis(thread.title.clone())
                                    .flex_1()
                                    .text_size(LabelSize::Small.px())
                                    .text_color(if selected {
                                        colors.text
                                    } else {
                                        colors.text_muted
                                    }),
                            )
                            .child(
                                div().flex_none().child(
                                    Label::new(thread.updated_label(now))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder),
                                ),
                            )
                            .on_click(move |_, _, cx| {
                                click.update(cx, |this, cx| this.select_thread(id, cx)).ok();
                            })
                            .context_menu(move |menu, _, _| {
                                let rename = menu_weak.clone();
                                let pin = menu_weak.clone();
                                let delete = menu_weak.clone();
                                let title = title.clone();
                                menu.header(title.clone())
                                    .entry(
                                        t("Rename"),
                                        Some(IconName::Pencil),
                                        move |window, cx| {
                                            rename
                                                .update(cx, |this, cx| {
                                                    this.start_rename(id, window, cx)
                                                })
                                                .ok();
                                        },
                                    )
                                    .entry(
                                        if pinned { t("Unpin") } else { t("Pin") },
                                        Some(IconName::Pin),
                                        move |_, cx| {
                                            pin.update(cx, |this, cx| this.toggle_pin(id, cx)).ok();
                                        },
                                    )
                                    .entry(t("Copy title"), Some(IconName::Copy), move |_, cx| {
                                        copy(title.to_string(), cx)
                                    })
                                    .separator()
                                    .item(
                                        ContextMenuItem::new(t("Delete"))
                                            .icon(IconName::Trash)
                                            .danger()
                                            .on_click(move |_, cx| {
                                                delete
                                                    .update(cx, |this, cx| {
                                                        this.delete_thread(id, cx)
                                                    })
                                                    .ok();
                                            }),
                                    )
                            });
                        div()
                            .w_full()
                            .h(row_height(cx))
                            .px_1p5()
                            .child(row)
                            .into_any_element()
                    }
                }
            })
            .collect()
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let colors = cx.theme().colors;
        let rows = self.sidebar_rows();
        let count = rows.len();
        let list = uniform_list(
            "assistant-sidebar-list",
            count,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                this.render_sidebar_rows(&rows, range, cx)
            }),
        )
        .track_scroll(self.sidebar_scroll.clone())
        .flex_1()
        .min_h_0()
        .py_1();

        v_flex()
            .flex_none()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .overflow_hidden()
            .bg(ui::chrome_background(cx))
            .border_r_1()
            .border_color(colors.border_variant)
            .child(div().p_2().flex_none().child(self.search.clone()))
            .child(if count == 0 {
                div()
                    .flex_1()
                    .p_4()
                    .text_center()
                    .text_size(rems_from_px(12.))
                    .text_color(colors.text_placeholder)
                    .child(t("No chats match your search."))
                    .into_any_element()
            } else {
                list.into_any_element()
            })
    }
}
