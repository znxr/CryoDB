use ui::prelude::*;

use crate::{ResultsView, clipboard::copy_to_clipboard, format::thousands, rows::PAGE_SIZES};

fn page_size_label(size: Option<usize>) -> String {
    match size {
        Some(size) => tf("{} / page", &[&thousands(size)]),
        None => t("All rows").to_owned(),
    }
}

impl ResultsView {
    pub(crate) fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let rows = self.filtered_rows();
        let pages = self.page_count();
        let range = self.page_range();
        let server = self
            .paging
            .server
            .clone()
            .map(|server| self.render_server_pager(&server, cx));
        let page_label = if let Some((label, _)) = server.as_ref() {
            label.clone()
        } else if range.is_empty() {
            t("No rows").to_owned()
        } else {
            let truncated = self
                .result
                .as_ref()
                .is_some_and(|result| result.is_truncated());
            let mut label = ui::tf(
                "Rows {}–{} of {}",
                &[
                    &thousands(range.start + 1),
                    &thousands(range.end),
                    &thousands(rows),
                ],
            );
            if truncated {
                label.push_str(ui::t("+ (row limit)"));
            }
            label
        };
        let filter_count = self.filters.len();
        let filtered_label = (filter_count > 0).then(|| {
            let count = if filter_count == 1 {
                t("1 filter").to_string()
            } else {
                tf("{} filters", &[&filter_count])
            };
            if self.is_filtered() {
                tf("{} · from {}", &[&count, &thousands(self.source_rows())])
            } else {
                count
            }
        });
        let last_page = pages - 1;
        let summary = self.summary.clone();
        let has_summary = summary.is_some();
        let numeric = summary.as_ref().is_some_and(|summary| summary.numeric);
        let summary_text = summary.map(|summary| summary.text);

        let summary_view = h_flex()
            .id("selection-summary")
            .flex_1()
            .gap_1p5()
            .min_w_0()
            .overflow_hidden()
            .context_menu({
                let summary = summary_text.clone();
                let view = weak.clone();
                move |menu, _, _| {
                    let text = summary.clone();
                    let clear = view.clone();
                    let all = view.clone();
                    menu.item(
                        ContextMenuItem::new(t("Copy summary"))
                            .icon(IconName::Copy)
                            .disabled(text.is_none())
                            .on_click(move |_, cx| {
                                if let Some(text) = text.as_ref() {
                                    copy_to_clipboard(cx, text.to_string());
                                }
                            }),
                    )
                    .entry(t("Select all"), Some(IconName::Table), move |_, cx| {
                        all.update(cx, |this, cx| this.select_all(cx)).ok();
                    })
                    .entry(
                        t("Clear selection"),
                        Some(IconName::Close),
                        move |_, cx| {
                            clear.update(cx, |this, cx| this.clear_selection(cx)).ok();
                        },
                    )
                }
            })
            .child(
                Icon::new(if numeric {
                    IconName::BarChart
                } else {
                    IconName::Table
                })
                .size(IconSize::XSmall)
                .color(if has_summary {
                    Color::Accent
                } else {
                    Color::Disabled
                }),
            )
            .child(
                Label::new(summary_text.unwrap_or_else(|| t("No selection").into()))
                    .size(LabelSize::Small)
                    .color(if has_summary {
                        Color::Default
                    } else {
                        Color::Placeholder
                    })
                    .mono()
                    .truncate(),
            );

        let page_view = h_flex()
            .flex_none()
            .gap_1p5()
            .child(
                Label::new(page_label)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .mono(),
            )
            .when_some(filtered_label, |this, label| {
                this.child(
                    h_flex()
                        .id("footer-filters")
                        .gap_1()
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|this| this.bg(colors.element_hover))
                        .tooltip(ui::Tooltip::text(t(
                            "Show or hide the filter bar. Right-click to clear.",
                        )))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_filter_bar(cx)))
                        .context_menu({
                            let view = weak.clone();
                            move |menu, _, _| {
                                let clear = view.clone();
                                menu.entry(
                                    t("Clear filters"),
                                    Some(IconName::FilterX),
                                    move |_, cx| {
                                        clear.update(cx, |this, cx| this.clear_filters(cx)).ok();
                                    },
                                )
                            }
                        })
                        .child(
                            Icon::new(IconName::Filter)
                                .size(IconSize::XSmall)
                                .color(Color::Accent),
                        )
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(Color::Accent)
                                .mono(),
                        ),
                )
            });

        let size_options = PAGE_SIZES.into_iter().map(Some).chain([None]).map(|size| {
            let view = weak.clone();
            SelectOption::new(page_size_label(size))
                .selected(size == self.page_size)
                .on_select(move |_, cx| {
                    view.update(cx, |this, cx| this.set_page_size(size, cx))
                        .ok();
                })
        });
        let size_select = Select::new("page-size", page_size_label(self.page_size))
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .options(size_options);

        let pager = h_flex()
            .gap_0p5()
            .child(
                IconButton::new("page-first", IconName::ArrowLeft)
                    .size(ButtonSize::Compact)
                    .disabled(self.page == 0)
                    .tooltip(t("First page · Ctrl Alt Home"))
                    .on_click(cx.listener(|this, _, _, cx| this.set_page(0, cx))),
            )
            .child(
                IconButton::new("page-prev", IconName::ChevronLeft)
                    .size(ButtonSize::Compact)
                    .disabled(self.page == 0)
                    .tooltip(t("Previous page · Ctrl ←"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let page = this.page.saturating_sub(1);
                        this.set_page(page, cx)
                    })),
            )
            .child(
                Label::new(format!(
                    "{} / {}",
                    thousands(self.page + 1),
                    thousands(pages)
                ))
                .size(LabelSize::XSmall)
                .color(Color::Placeholder)
                .mono(),
            )
            .child(
                IconButton::new("page-next", IconName::ChevronRight)
                    .size(ButtonSize::Compact)
                    .disabled(self.page >= last_page)
                    .tooltip(t("Next page · Ctrl →"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let page = this.page + 1;
                        this.set_page(page, cx)
                    })),
            )
            .child(
                IconButton::new("page-last", IconName::ArrowRight)
                    .size(ButtonSize::Compact)
                    .disabled(self.page >= last_page)
                    .tooltip(t("Last page · Ctrl Alt End"))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_page(last_page, cx))),
            );

        h_flex()
            .w_full()
            .flex_none()
            .h(ui::panel_footer_height(cx))
            .px_2()
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .child(summary_view)
            .child(page_view)
            .map(|this| match server {
                Some((_, controls)) => this.child(controls),
                None => this
                    .when(pages > 1, |this| this.child(pager))
                    .child(size_select),
            })
            .into_any_element()
    }
}
