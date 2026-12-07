use ui::prelude::*;

use crate::{filter::LevelFilter, item::ConsoleItem};

impl ConsoleItem {
    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();

        let levels = LevelFilter::ALL.iter().enumerate().fold(
            SegmentedControl::new("console-levels")
                .size(ButtonSize::Compact)
                .selected(self.level.index()),
            |control, (slot, filter)| {
                control.option(format!("{} {}", filter.label(), self.counts[slot]), None)
            },
        );
        let levels = {
            let weak = weak.clone();
            levels.on_select(move |ix, _, cx| {
                let Some(level) = LevelFilter::ALL.get(ix).copied() else {
                    return;
                };
                weak.update(cx, |this, cx| this.set_level(level, cx)).ok();
            })
        };

        let source_label = self
            .source
            .clone()
            .unwrap_or_else(|| SharedString::from(t("All sources")));
        let all_option = {
            let weak = weak.clone();
            SelectOption::new(t("All sources"))
                .icon(IconName::Layers)
                .selected(self.source.is_none())
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| this.set_source(None, cx)).ok();
                })
        };
        let source_options = self.sources.iter().map(|source| {
            let weak = weak.clone();
            let value = source.clone();
            SelectOption::new(source.clone())
                .icon(IconName::Database)
                .selected(self.source.as_ref() == Some(source))
                .on_select(move |_, cx| {
                    let value = value.clone();
                    weak.update(cx, |this, cx| this.set_source(Some(value), cx))
                        .ok();
                })
        });
        let source = Select::new("console-source", source_label)
            .icon(IconName::Filter)
            .size(ButtonSize::Compact)
            .placeholder(self.source.is_none())
            .option(all_option)
            .options(source_options);

        let paused = self.paused;
        let has_lines = !self.visible.is_empty();
        let store_empty = self.store.read(cx).lines().is_empty();

        h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_1p5()
            .flex_wrap()
            .gap_x_2()
            .gap_y_1p5()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .child(div().flex_none().child(levels))
            .child(div().flex_none().child(source))
            .child(div().flex_1().min_w(px(160.)).child(self.search.clone()))
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .child(
                        Button::new(
                            "console-pause",
                            if paused { t("Resume") } else { t("Pause") },
                        )
                        .size(ButtonSize::Compact)
                        .selected(paused)
                        .tooltip(if paused {
                            t("Show new lines and follow the end of the log")
                        } else {
                            t("Hold new lines so the log stops moving")
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| this.set_paused(!paused, cx),
                        )),
                    )
                    .child(
                        IconButton::new("console-wrap", IconName::CornerDownLeft)
                            .size(ButtonSize::Compact)
                            .selected(self.wrap)
                            .tooltip(t("Wrap long lines"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.wrap = !this.wrap;
                                cx.notify();
                            })),
                    )
                    .child(
                        IconButton::new("console-save", IconName::Download)
                            .size(ButtonSize::Compact)
                            .disabled(!has_lines)
                            .tooltip(t("Save visible lines…"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let text = this.visible_text(cx);
                                results::save_text_as("cryo-console.log".to_string(), text, cx);
                            })),
                    )
                    .child(
                        IconButton::new("console-clear", IconName::Trash)
                            .size(ButtonSize::Compact)
                            .disabled(store_empty)
                            .tooltip(t("Clear console"))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.selected = None;
                                this.store.update(cx, |store, cx| store.clear(cx));
                            })),
                    ),
            )
    }
}
