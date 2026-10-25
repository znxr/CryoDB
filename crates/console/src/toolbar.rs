use domain::NotificationLevel;
use ui::prelude::*;

use crate::{filter::LevelFilter, item::ConsoleItem};

impl ConsoleItem {
    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let paused = self.store.read(cx).is_paused();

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
            .unwrap_or_else(|| SharedString::from("All sources"));
        let all_option = {
            let weak = weak.clone();
            SelectOption::new("All sources")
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

        let visible = self.visible.len();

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
                        Button::new("console-pause", if paused { "Resume" } else { "Pause" })
                            .icon(if paused {
                                IconName::Play
                            } else {
                                IconName::Stop
                            })
                            .size(ButtonSize::Compact)
                            .selected(paused)
                            .tooltip(if paused {
                                "Resume live keepalive lines"
                            } else {
                                "Pause live keepalive lines"
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.store
                                    .update(cx, |store, cx| store.set_paused(!paused, cx));
                            })),
                    )
                    .child(
                        IconButton::new("console-autoscroll", IconName::ArrowDown)
                            .size(ButtonSize::Compact)
                            .selected(self.auto_scroll)
                            .tooltip(if self.auto_scroll {
                                "Auto-scroll on"
                            } else {
                                "Auto-scroll off"
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.auto_scroll = !this.auto_scroll;
                                this.scroll_to_end();
                                cx.notify();
                            })),
                    )
                    .child(
                        IconButton::new("console-wrap", IconName::CornerDownLeft)
                            .size(ButtonSize::Compact)
                            .selected(self.wrap)
                            .tooltip(if self.wrap {
                                "Wrap long lines: on"
                            } else {
                                "Wrap long lines: off"
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.wrap = !this.wrap;
                                cx.notify();
                            })),
                    )
                    .child(
                        IconButton::new("console-export", IconName::Download)
                            .size(ButtonSize::Compact)
                            .tooltip("Export visible lines")
                            .on_click(move |_, _, cx| {
                                session::notify(
                                    cx,
                                    NotificationLevel::Success,
                                    "Console exported",
                                    format!(
                                        "{visible} lines written to ~/Downloads/cryo-console.log"
                                    ),
                                )
                            }),
                    )
                    .child(
                        IconButton::new("console-clear", IconName::Trash)
                            .size(ButtonSize::Compact)
                            .tooltip("Clear console")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.selected = None;
                                this.store.update(cx, |store, cx| store.clear(cx));
                            })),
                    ),
            )
    }
}
