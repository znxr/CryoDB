use gpui::ClipboardItem;
use ui::prelude::*;

use crate::{ResultsView, format::thousands, rows::PAGE_SIZES};

impl ResultsView {
    pub(crate) fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let rows = self.filtered_rows();
        let pages = self.page_count();
        let range = self.page_range();
        let page_label = if range.is_empty() {
            "No rows".to_owned()
        } else {
            format!(
                "Rows {}–{} of {}",
                thousands(range.start + 1),
                thousands(range.end),
                thousands(rows)
            )
        };
        let filtered_label = self.is_filtered().then(|| {
            format!(
                "{} of {} rows",
                thousands(rows),
                thousands(self.source_rows())
            )
        });
        let last_page = pages - 1;
        let summary = self.summary.clone();
        let numeric = summary
            .as_ref()
            .is_some_and(|summary| summary.starts_with("Count"));

        let summary_view = h_flex()
            .id("selection-summary")
            .flex_1()
            .gap_1p5()
            .min_w_0()
            .overflow_hidden()
            .context_menu({
                let summary = summary.clone();
                let view = weak.clone();
                move |menu, _, _| {
                    let text = summary.clone();
                    let clear = view.clone();
                    let all = view.clone();
                    menu.item(
                        ContextMenuItem::new("Copy summary")
                            .icon(IconName::Copy)
                            .disabled(text.is_none())
                            .on_click(move |_, cx| {
                                if let Some(text) = text.as_ref() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        text.to_string(),
                                    ));
                                    session::notify(
                                        cx,
                                        domain::NotificationLevel::Success,
                                        "Copied to clipboard",
                                        text.clone(),
                                    );
                                }
                            }),
                    )
                    .entry("Select all", Some(IconName::Table), move |_, cx| {
                        all.update(cx, |this, cx| this.select_all(cx)).ok();
                    })
                    .entry(
                        "Clear selection",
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
                .color(if summary.is_some() {
                    Color::Accent
                } else {
                    Color::Disabled
                }),
            )
            .child(
                Label::new(
                    summary.unwrap_or_else(|| "Click a cell to select · drag to extend".into()),
                )
                .size(LabelSize::Small)
                .color(if self.summary.is_some() {
                    Color::Default
                } else {
                    Color::Placeholder
                })
                .mono()
                .truncate(),
            );

        let page_view = div()
            .id("page-label")
            .context_menu({
                let view = weak.clone();
                move |menu, _, _| {
                    let (first, last) = (view.clone(), view.clone());
                    menu.entry("First page", Some(IconName::ChevronLeft), move |_, cx| {
                        first.update(cx, |this, cx| this.set_page(0, cx)).ok();
                    })
                    .entry(
                        "Last page",
                        Some(IconName::ChevronRight),
                        move |_, cx| {
                            last.update(cx, |this, cx| this.set_page(last_page, cx))
                                .ok();
                        },
                    )
                }
            })
            .child(
                Label::new(page_label)
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .mono(),
            );

        let size_label = match self.page_size {
            Some(size) => format!("{} / page", thousands(size)),
            None => "All rows".to_owned(),
        };
        let size_options = PAGE_SIZES.into_iter().map(Some).chain([None]).map(|size| {
            let view = weak.clone();
            let label = match size {
                Some(size) => format!("{} rows", thousands(size)),
                None => "All rows".to_owned(),
            };
            let option = SelectOption::new(label)
                .selected(size == self.page_size)
                .on_select(move |_, cx| {
                    view.update(cx, |this, cx| this.set_page_size(size, cx))
                        .ok();
                });
            if size.is_none() {
                option.detail("no paging")
            } else {
                option
            }
        });
        let size_select = Select::new("page-size", size_label)
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Ghost)
            .options(size_options);

        let pager = h_flex()
            .gap_0p5()
            .child(
                IconButton::new("page-first", IconName::ArrowLeft)
                    .size(ButtonSize::Compact)
                    .disabled(self.page == 0)
                    .tooltip("First page")
                    .on_click(cx.listener(|this, _, _, cx| this.set_page(0, cx))),
            )
            .child(
                IconButton::new("page-prev", IconName::ChevronLeft)
                    .size(ButtonSize::Compact)
                    .disabled(self.page == 0)
                    .tooltip("Previous page")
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
                    .tooltip("Next page")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let page = this.page + 1;
                        this.set_page(page, cx)
                    })),
            )
            .child(
                IconButton::new("page-last", IconName::ArrowRight)
                    .size(ButtonSize::Compact)
                    .disabled(self.page >= last_page)
                    .tooltip("Last page")
                    .on_click(cx.listener(move |this, _, _, cx| this.set_page(last_page, cx))),
            );

        h_flex()
            .w_full()
            .flex_none()
            .h(px(30.))
            .px_2()
            .gap_2()
            .border_t_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .child(summary_view)
            .when_some(filtered_label, |this, label| {
                this.child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .child(
                            Icon::new(IconName::ListFilter)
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
            })
            .child(page_view)
            .when(self.page_size.is_some(), |this| this.child(pager))
            .child(size_select)
            .into_any_element()
    }
}
