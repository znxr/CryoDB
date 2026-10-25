use ui::prelude::*;

use crate::{
    ResultsView, clipboard::copy_to_clipboard, export::ExportFormat, results_view::ResultsTab,
};

const TABS: [(ResultsTab, &str, IconName); 3] = [
    (ResultsTab::Data, "Results", IconName::Table),
    (ResultsTab::Messages, "Messages", IconName::Terminal),
    (ResultsTab::Plan, "Plan", IconName::Zap),
];

impl ResultsView {
    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let data_tab = self.tab == ResultsTab::Data;
        let statement = self
            .result
            .as_ref()
            .map(|result| result.statement().to_owned());
        let hidden = self
            .layout
            .as_ref()
            .map(|layout| layout.hidden_count())
            .unwrap_or(0);

        let tab_strip = h_flex()
            .id("results-tabs")
            .gap_1()
            .when_some(statement, |this, statement| {
                this.context_menu(move |menu, _, _| {
                    let statement = statement.clone();
                    menu.entry("Copy statement", Some(IconName::Copy), move |_, cx| {
                        copy_to_clipboard(cx, statement.clone());
                    })
                })
            })
            .children(TABS.into_iter().map(|(tab, label, icon)| {
                Button::new(label, label)
                    .icon(icon)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .selected(self.tab == tab)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
            }));

        let export = Select::new("results-export", "Export")
            .icon(IconName::Download)
            .size(ButtonSize::Compact)
            .disabled(self.exporting.is_some())
            .tooltip("Save the rows as shown to a file")
            .options(ExportFormat::ALL.into_iter().map(|format| {
                let view = weak.clone();
                SelectOption::new(format.label())
                    .icon(format.icon())
                    .detail(format!(".{}", format.extension()))
                    .on_select(move |_, cx| {
                        view.update(cx, |this, cx| this.start_export(format, cx))
                            .ok();
                    })
            }));

        h_flex()
            .w_full()
            .flex_none()
            .h(px(38.))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(tab_strip)
            .child(div().flex_1())
            .when_some(self.exporting.clone(), |this, label| {
                this.child(
                    h_flex()
                        .gap_1p5()
                        .pr_2()
                        .child(
                            Spinner::new()
                                .id("export-spinner")
                                .size(IconSize::XSmall)
                                .color(Color::Accent),
                        )
                        .child(
                            Label::new(label)
                                .size(LabelSize::Small)
                                .color(Color::Accent),
                        ),
                )
            })
            .when_some(self.result.as_ref(), |this, result| {
                this.child(
                    div().pr_2().child(
                        Label::new(format!("{} ms", result.elapsed().as_millis()))
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .mono(),
                    ),
                )
            })
            .when(data_tab && self.result.is_some(), |this| {
                this.child(div().h(px(16.)).child(Divider::vertical().strong()))
                    .when(hidden > 0, |this| {
                        this.child(
                            Button::new("results-hidden", format!("{hidden} hidden"))
                                .icon(IconName::EyeOff)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Ghost)
                                .tooltip("Show all columns")
                                .on_click(cx.listener(|this, _, _, cx| this.show_all_columns(cx))),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_0p5()
                            .child(
                                IconButton::new("results-filter", IconName::Filter)
                                    .size(ButtonSize::Compact)
                                    .selected(self.filter_bar)
                                    .tooltip("Filter rows")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.toggle_filter_bar(cx)),
                                    ),
                            )
                            .when(!self.filters.is_empty(), |this| {
                                this.child(CountBadge::new(self.filters.len()))
                            }),
                    )
                    .child(
                        IconButton::new("results-copy", IconName::Copy)
                            .size(ButtonSize::Compact)
                            .disabled(self.selection.is_none())
                            .tooltip_with_key("Copy selection", "Ctrl C")
                            .on_click(cx.listener(|this, _, _, cx| this.copy_selection(cx))),
                    )
                    .child(export)
            })
            .into_any_element()
    }
}
