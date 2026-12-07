use ui::prelude::*;

use crate::{
    ResultsView, clipboard::copy_to_clipboard, export::ExportFormat, results_view::ResultsTab,
};

const TABS: [(ResultsTab, &str, IconName); 4] = [
    (ResultsTab::Data, "Results", IconName::Table),
    (ResultsTab::Messages, "Messages", IconName::Terminal),
    (ResultsTab::Plan, "Plan", IconName::Zap),
    (ResultsTab::Chart, "Chart", IconName::BarChart),
];

impl ResultsView {
    pub(crate) fn render_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let compact = self.toolbar_width.below(700.);
        let probe = self.toolbar_width.probe(cx.entity_id());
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
                    menu.entry(t("Copy statement"), Some(IconName::Copy), move |_, cx| {
                        copy_to_clipboard(cx, statement.clone());
                    })
                })
            })
            .children(TABS.into_iter().map(|(tab, label, icon)| {
                let selected = self.tab == tab;
                if compact {
                    IconButton::new(label, icon)
                        .size(ButtonSize::Compact)
                        .selected(selected)
                        .tooltip(t(label))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                        .into_any_element()
                } else {
                    Button::new(label, t(label))
                        .icon(icon)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .selected(selected)
                        .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                        .into_any_element()
                }
            }));

        let export = Select::new("results-export", t("Export"))
            .icon(IconName::Download)
            .size(ButtonSize::Compact)
            .disabled(self.exporting.is_some())
            .tooltip(t("Save the rows as shown to a file"))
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

        let active_set = self.active_set();
        let locked = !self.changes.is_empty();
        let sets = (data_tab && self.sets.len() > 1).then(|| {
            h_flex()
                .id("results-sets")
                .gap_0p5()
                .pl_1()
                .ml_1()
                .border_l_1()
                .border_color(colors.border_variant)
                .children(self.sets.iter().enumerate().map(|(ix, set)| {
                    let statement: String = set
                        .statement()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let rows = set.row_count();
                    Button::new(("results-set", ix), format!("{} {}", t("Result"), ix + 1))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .selected(active_set == Some(ix))
                        .disabled(locked && active_set != Some(ix))
                        .tooltip(format!(
                            "{} {} · {}",
                            crate::format::thousands(rows),
                            t("rows"),
                            statement.chars().take(160).collect::<String>()
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| this.select_set(ix, cx)))
                }))
        });

        let edit_status = (data_tab && self.result.is_some())
            .then(|| self.render_edit_status(cx))
            .flatten();

        h_flex()
            .relative()
            .w_full()
            .flex_none()
            .h(ui::density_rems(38., 32., cx))
            .px_2()
            .gap_1()
            .overflow_hidden()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(probe)
            .child(div().flex_none().child(tab_strip))
            .children(sets.map(|sets| div().min_w_0().overflow_hidden().child(sets)))
            .children(edit_status.map(|status| div().min_w_0().overflow_hidden().child(status)))
            .child(div().flex_1().min_w_0())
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
            .when_some(self.result.as_ref().filter(|_| !compact), |this, result| {
                this.child(
                    div().flex_none().pr_2().child(
                        Label::new(format!("{} ms", result.elapsed().as_millis()))
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .mono(),
                    ),
                )
            })
            .when(data_tab && self.result.is_some(), |this| {
                this.child(
                    div()
                        .h(rems_from_px(16.))
                        .child(Divider::vertical().strong()),
                )
                .when(hidden > 0, |this| {
                    this.child(
                        Button::new("results-hidden", ui::tf("{} hidden", &[&hidden]))
                            .icon(IconName::EyeOff)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .tooltip(t("Show all columns"))
                            .on_click(cx.listener(|this, _, _, cx| this.show_all_columns(cx))),
                    )
                })
                .when(!self.semantic_columns(cx).is_empty(), |this| {
                    this.child(
                        IconButton::new("results-semantic", IconName::Sparkles)
                            .size(ButtonSize::Compact)
                            .tooltip(t("Semantic search over the vector column"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_semantic_search(window, cx)
                            })),
                    )
                })
                .child(
                    h_flex()
                        .gap_0p5()
                        .child(
                            IconButton::new("results-filter", IconName::Filter)
                                .size(ButtonSize::Compact)
                                .selected(self.filter_bar)
                                .tooltip(t("Filter rows"))
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_filter_bar(cx))),
                        )
                        .when(!self.filters.is_empty(), |this| {
                            this.child(CountBadge::new(self.filters.len()))
                        }),
                )
                .child(
                    IconButton::new("results-copy", IconName::Copy)
                        .size(ButtonSize::Compact)
                        .disabled(self.selection.is_none())
                        .tooltip_with_key(
                            t("Copy selection"),
                            ui::action_key(&actions::grid::CopySelection, cx).unwrap_or_default(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.copy_selection(cx))),
                )
                .child(export)
            })
            .into_any_element()
    }

    fn render_edit_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (icon, label, color) = self.editing_status()?;
        let colors = cx.theme().colors;
        let tooltip: SharedString = match self.read_only_reason() {
            Some(reason) => reason,
            None if self.changes.is_empty() => SharedString::from(t(
                "Editable · Double-click, Enter or type to edit a cell. Delete marks rows, Ctrl S saves.",
            )),
            None => SharedString::from(t("Changes are kept here until you save or discard them")),
        };
        let status = h_flex()
            .id("results-edit-status")
            .ml_2()
            .px_1p5()
            .gap_1()
            .rounded_md()
            .when(color == Color::Warning, |this| {
                this.bg(colors.warning.opacity(0.12))
            })
            .tooltip(ui::Tooltip::text(tooltip))
            .child(Icon::new(icon).size(IconSize::XSmall).color(color))
            .child(Label::new(label).size(LabelSize::Small).color(color));
        let ready = self.ready_source().is_some();
        let add = IconButton::new("results-add-row", IconName::Plus)
            .size(ButtonSize::Compact)
            .tooltip_with_key(t("Add row"), t("Insert"))
            .on_click(cx.listener(|this, _, window, cx| this.add_row(window, cx)));
        let history = (self.can_undo() || self.can_redo()).then(|| {
            h_flex()
                .child(
                    IconButton::new("results-undo", IconName::Undo)
                        .size(ButtonSize::Compact)
                        .disabled(!self.can_undo())
                        .tooltip_with_key(
                            t("Undo change"),
                            ui::action_key(&actions::grid::UndoChange, cx).unwrap_or_default(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.undo(window, cx))),
                )
                .child(
                    IconButton::new("results-redo", IconName::Redo)
                        .size(ButtonSize::Compact)
                        .disabled(!self.can_redo())
                        .tooltip_with_key(
                            t("Redo change"),
                            ui::action_key(&actions::grid::RedoChange, cx).unwrap_or_default(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| this.redo(window, cx))),
                )
        });
        if self.changes.is_empty() {
            return Some(
                h_flex()
                    .gap_1()
                    .child(status)
                    .when(ready, |this| this.child(add))
                    .children(history)
                    .into_any_element(),
            );
        }
        let applying = self.edit.applying;
        let armed = self.production_armed();
        let sql = self.pending_sql();
        Some(
            h_flex()
                .gap_1()
                .child(status)
                .child(add)
                .children(history)
                .when(applying, |this| {
                    this.child(
                        Spinner::new()
                            .id("results-apply-spinner")
                            .size(IconSize::XSmall)
                            .color(Color::Accent),
                    )
                })
                .child(
                    IconButton::new("results-copy-changes", IconName::Code)
                        .size(ButtonSize::Compact)
                        .tooltip(t("Copy the SQL these changes run"))
                        .on_click(move |_, _, cx| {
                            if let Some(sql) = sql.clone() {
                                copy_to_clipboard(cx, sql);
                            }
                        }),
                )
                .child(
                    Button::new("results-discard", t("Discard"))
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .disabled(applying)
                        .on_click(cx.listener(|this, _, _, cx| this.discard_changes(cx))),
                )
                .child(
                    Button::new(
                        "results-apply",
                        if armed {
                            t("Confirm on Production")
                        } else {
                            t("Save changes")
                        },
                    )
                    .icon(if armed {
                        IconName::AlertTriangle
                    } else {
                        IconName::Check
                    })
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Filled)
                    .disabled(applying)
                    .tooltip(if armed {
                        t("This connection is Production. Click again to write these changes.")
                    } else {
                        t("Save to the database (Ctrl S)")
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.apply_changes(cx))),
                )
                .into_any_element(),
        )
    }
}
