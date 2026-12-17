use std::{ops::Range, sync::Arc};

use actions::{assistant::Ask, workspace::OpenSql};
use domain::{ResultSet, Value};
use gpui::{Focusable, uniform_list};
use session::compare::{DETAIL_ROWS, SyncTarget, sync_sql};
use ui::{EmptyState, SegmentedControl, Spinner, prelude::*};

use crate::item::{Phase, Report, Side, TableCompareItem, View};

const VALUE_CHARS: usize = 48;
const EXPLAIN_STATEMENTS: usize = 12;

fn explain_prompt(report: &Report) -> String {
    let diff = &report.diff;
    let mut prompt = format!(
        "I compared two tables in Cryo.\nSource: {} · {}\nTarget: {} · {}\n\nIdentical rows: {}\nChanged rows: {}\nOnly in source: {}\nOnly in target: {}\nRows matched by primary key: {}\n",
        report.source.label,
        report.source.table,
        report.target.label,
        report.target.table,
        diff.identical,
        diff.changed_total,
        diff.only_source_total,
        diff.only_target_total,
        if diff.keyed { "yes" } else { "no" },
    );
    if !report.schema.is_empty() {
        prompt.push_str("\nColumn differences:\n");
        for column in &report.schema {
            prompt.push_str(&format!(
                "- {}: source {}, target {}\n",
                column.column,
                column.source.as_deref().unwrap_or("missing"),
                column.target.as_deref().unwrap_or("missing")
            ));
        }
    }
    let statements = report.sync_statements();
    if !statements.is_empty() {
        prompt
            .push_str("\nSample statements that would make the target match the source:\n```sql\n");
        for statement in statements.iter().take(EXPLAIN_STATEMENTS) {
            prompt.push_str(statement);
            prompt.push('\n');
        }
        prompt.push_str("```\n");
    }
    prompt.push_str("\nExplain what these differences mean, what likely caused them, and what I should check before syncing. Do not run anything.");
    prompt
}

fn shown(value: &Value) -> String {
    let text = match value {
        Value::Null => return String::from("NULL"),
        Value::Bool(flag) => flag.to_string(),
        Value::Int(int) => int.to_string(),
        Value::Float(float) => float.to_string(),
        Value::Text(text) => text.replace(['\n', '\r', '\t'], " "),
    };
    if text.chars().count() > VALUE_CHARS {
        let cut: String = text.chars().take(VALUE_CHARS).collect();
        format!("{cut}…")
    } else {
        text
    }
}

fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl Report {
    fn key_label(&self, rows: &dyn ResultSet, row: usize, source: bool) -> String {
        self.diff
            .key
            .iter()
            .take(3)
            .map(|ix| {
                let (a, b) = self.diff.columns[*ix];
                let column = if source { a } else { b };
                format!(
                    "{}={}",
                    rows.columns()[column].name,
                    shown(&rows.value(row, column))
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn row_summary(&self, rows: &dyn ResultSet, row: usize, source: bool) -> String {
        self.diff
            .columns
            .iter()
            .enumerate()
            .filter(|(ix, _)| !self.diff.key.contains(ix))
            .take(8)
            .map(|(_, (a, b))| {
                let column = if source { *a } else { *b };
                format!(
                    "{}={}",
                    rows.columns()[column].name,
                    shown(&rows.value(row, column))
                )
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(crate) fn sync_statements(&self) -> Vec<String> {
        sync_sql(
            &self.diff,
            self.source.rows.as_ref(),
            self.target.rows.as_ref(),
            &SyncTarget {
                driver: self.target.driver,
                schema: &self.target.schema,
                table: &self.target.table,
            },
        )
    }

    fn partial(&self) -> bool {
        self.diff.changed_total > self.diff.changed.len()
            || self.diff.only_source_total > self.diff.only_source.len()
            || self.diff.only_target_total > self.diff.only_target.len()
            || self.source.truncated
            || self.target.truncated
    }
}

impl TableCompareItem {
    fn endpoint_picker(&self, side: Side, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let endpoint = self.endpoint(side).clone();
        let label = Self::connection_label(endpoint.connection, cx)
            .unwrap_or_else(|| SharedString::from(t("Choose connection")));
        let weak = cx.entity().downgrade();
        let options = Self::sql_connections(cx)
            .into_iter()
            .map(|(id, name, driver)| {
                let weak = weak.clone();
                SelectOption::new(name)
                    .detail(driver.info().name)
                    .selected(endpoint.connection == Some(id))
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| this.set_connection(side, id, cx))
                            .ok();
                    })
            });
        h_flex()
            .gap_1p5()
            .child(
                Label::new(match side {
                    Side::Source => t("Source"),
                    Side::Target => t("Target"),
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .child(
                Select::new(
                    match side {
                        Side::Source => "compare-source-connection",
                        Side::Target => "compare-target-connection",
                    },
                    label,
                )
                .icon(IconName::Database)
                .size(ButtonSize::Compact)
                .style(ButtonStyle::Outlined)
                .placeholder(endpoint.connection.is_none())
                .options(options),
            )
            .child(div().w(rems_from_px(200.)).child(endpoint.input))
    }

    fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let running = self.is_running();
        let source = self.endpoint_picker(Side::Source, cx);
        let target = self.endpoint_picker(Side::Target, cx);
        h_flex()
            .w_full()
            .flex_none()
            .flex_wrap()
            .gap_3()
            .px_4()
            .py_2p5()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(ui::chrome_background(cx))
            .child(source)
            .child(
                IconButton::new("compare-swap", IconName::ArrowLeftRight)
                    .size(ButtonSize::Compact)
                    .tooltip(t("Swap source and target"))
                    .disabled(running)
                    .on_click(cx.listener(|this, _, _, cx| this.swap(cx))),
            )
            .child(target)
            .child(div().flex_1())
            .child(if running {
                Button::new("compare-cancel", t("Cancel"))
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx)))
                    .into_any_element()
            } else {
                Button::new("compare-run", t("Compare"))
                    .icon(IconName::GitCompare)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Filled)
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx)))
                    .into_any_element()
            })
    }

    fn render_summary(
        &self,
        report: &Arc<Report>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let diff = &report.diff;
        let views = [
            (View::Changed, t("Changed"), diff.changed_total, diff.keyed),
            (
                View::OnlySource,
                t("Only in source"),
                diff.only_source_total,
                true,
            ),
            (
                View::OnlyTarget,
                t("Only in target"),
                diff.only_target_total,
                true,
            ),
            (View::Schema, t("Schema"), report.schema.len(), true),
        ];
        let visible: Vec<_> = views.iter().filter(|(_, _, _, shown)| *shown).collect();
        let selected = visible
            .iter()
            .position(|(view, _, _, _)| *view == self.view)
            .unwrap_or(0);
        let weak = cx.entity().downgrade();
        let order: Vec<View> = visible.iter().map(|(view, _, _, _)| *view).collect();
        let control = visible
            .iter()
            .fold(
                SegmentedControl::new("compare-views")
                    .size(ButtonSize::Compact)
                    .selected(selected),
                |control, (_, label, count, _)| {
                    control.option(format!("{label} {}", thousands(*count)), None)
                },
            )
            .on_select(move |index, _, cx| {
                if let Some(view) = order.get(index).copied() {
                    weak.update(cx, |this, cx| this.set_view(view, cx)).ok();
                }
            });
        let statements = report.sync_statements();
        let partial = report.partial();
        let sync_report = report.clone();
        let identical = diff.is_identical() && report.schema.is_empty();
        let note = if identical {
            tf("Identical · {} rows", &[&thousands(diff.identical)])
        } else {
            tf("{} identical rows", &[&thousands(diff.identical)])
        };
        let warning = if report.source.truncated || report.target.truncated {
            Some(tf(
                "Only the first {} rows of each side were compared",
                &[&thousands(crate::item::MAX_ROWS)],
            ))
        } else if !diff.keyed {
            Some(String::from(t(
                "No primary key: rows were matched on every shared column",
            )))
        } else {
            None
        };
        let compared = format!(
            "{} · {}  ⟷  {} · {}",
            report.source.label, report.source.table, report.target.label, report.target.table
        );
        v_flex()
            .w_full()
            .flex_none()
            .gap_1p5()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                Label::new(compared)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted)
                    .truncate(),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(control)
                    .child(
                        Label::new(note)
                            .size(LabelSize::Small)
                            .color(if identical { Color::Success } else { Color::Muted }),
                    )
                    .child(div().flex_1())
                    .when(!identical && workspace::ai_enabled(cx), |this| {
                        let prompt = explain_prompt(report);
                        this.child(
                            Button::new("compare-explain", t("Explain with AI"))
                                .icon(IconName::Sparkles)
                                .size(ButtonSize::Compact)
                                .style(ButtonStyle::Outlined)
                                .tooltip(t("Ask Cryo AI what these differences mean"))
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(Ask {
                                            prompt: SharedString::from(prompt.clone()),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                    })
                    .child(
                        Button::new("compare-sync", t("Open sync SQL"))
                            .icon(IconName::FileCode)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Outlined)
                            .disabled(statements.is_empty())
                            .tooltip(if partial {
                                tf(
                                    "Statements that make the target match the source. Only the first {} differences of each kind are included.",
                                    &[&thousands(DETAIL_ROWS)],
                                )
                            } else {
                                String::from(t("Statements that make the target match the source, opened in an editor tab for the target. Nothing runs until you run it."))
                            })
                            .on_click(move |_, window, cx| {
                                let sql = sync_report.sync_statements().join("\n");
                                window.dispatch_action(
                                    Box::new(OpenSql {
                                        connection: Some(sync_report.target.connection),
                                        title: SharedString::from(format!(
                                            "sync-{}.sql",
                                            sync_report.target.table
                                        )),
                                        sql: sql.into(),
                                    }),
                                    cx,
                                );
                            }),
                    ),
            )
            .when_some(warning, |this, warning| {
                this.child(
                    h_flex()
                        .gap_1p5()
                        .child(
                            Icon::new(IconName::AlertTriangle)
                                .size(IconSize::XSmall)
                                .color(Color::Warning),
                        )
                        .child(
                            Label::new(warning)
                                .size(LabelSize::XSmall)
                                .color(Color::Warning),
                        ),
                )
            })
    }

    fn detail_count(&self, report: &Report) -> usize {
        match self.view {
            View::Schema => report.schema.len(),
            View::Changed => report.diff.changed.len(),
            View::OnlySource => report.diff.only_source.len(),
            View::OnlyTarget => report.diff.only_target.len(),
        }
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(report) = self.report.clone() else {
            return Vec::new();
        };
        let colors = cx.theme().colors;
        let syntax = cx.theme().syntax;
        range
            .map(|ix| {
                let row = h_flex()
                    .id(("compare-row", ix))
                    .w_full()
                    .h(rems_from_px(30.))
                    .px_4()
                    .gap_3()
                    .border_b_1()
                    .border_color(colors.border_variant.opacity(0.5))
                    .overflow_hidden();
                match self.view {
                    View::Schema => {
                        let change = &report.schema[ix];
                        let (badge, color) = match (&change.source, &change.target) {
                            (Some(_), None) => (t("only source"), Color::Success),
                            (None, Some(_)) => (t("only target"), Color::Danger),
                            _ => (t("differs"), Color::Warning),
                        };
                        row.child(
                            div()
                                .w(rems_from_px(90.))
                                .flex_none()
                                .child(Label::new(badge).size(LabelSize::XSmall).color(color)),
                        )
                        .child(
                            Label::new(change.column.to_string())
                                .size(LabelSize::Small)
                                .medium(),
                        )
                        .child(
                            Label::new(format!(
                                "{} → {}",
                                change.source.as_deref().unwrap_or("—"),
                                change.target.as_deref().unwrap_or("—")
                            ))
                            .size(LabelSize::Small)
                            .mono()
                            .color(Color::Muted)
                            .truncate(),
                        )
                        .into_any_element()
                    }
                    View::Changed => {
                        let change = &report.diff.changed[ix];
                        let source = report.source.rows.as_ref();
                        let target = report.target.rows.as_ref();
                        let key = report.key_label(source, change.source, true);
                        let cells = change.columns.iter().take(6).map(|column| {
                            let (a, b) = report.diff.columns[*column];
                            h_flex()
                                .flex_none()
                                .gap_1()
                                .child(
                                    Label::new(source.columns()[a].name.to_string())
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted),
                                )
                                .child(
                                    Label::new(shown(&target.value(change.target, b)))
                                        .size(LabelSize::Small)
                                        .mono()
                                        .color(Color::Custom(syntax.string.opacity(0.7))),
                                )
                                .child(Label::new("→").size(LabelSize::XSmall).color(Color::Muted))
                                .child(
                                    Label::new(shown(&source.value(change.source, a)))
                                        .size(LabelSize::Small)
                                        .mono()
                                        .color(Color::Accent),
                                )
                        });
                        row.child(
                            div()
                                .flex_none()
                                .child(Label::new(key).size(LabelSize::Small).mono().medium()),
                        )
                        .children(cells)
                        .into_any_element()
                    }
                    View::OnlySource | View::OnlyTarget => {
                        let source_side = self.view == View::OnlySource;
                        let (rows, list) = if source_side {
                            (report.source.rows.as_ref(), &report.diff.only_source)
                        } else {
                            (report.target.rows.as_ref(), &report.diff.only_target)
                        };
                        let data_row = list[ix];
                        row.child(
                            Icon::new(if source_side {
                                IconName::Plus
                            } else {
                                IconName::Minus
                            })
                            .size(IconSize::XSmall)
                            .color(if source_side {
                                Color::Success
                            } else {
                                Color::Danger
                            }),
                        )
                        .child(
                            div().flex_none().child(
                                Label::new(report.key_label(rows, data_row, source_side))
                                    .size(LabelSize::Small)
                                    .mono()
                                    .medium(),
                            ),
                        )
                        .child(
                            Label::new(report.row_summary(rows, data_row, source_side))
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .into_any_element()
                    }
                }
            })
            .collect()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        match &self.phase {
            Phase::Idle if self.report.is_none() => {
                return div()
                    .flex_1()
                    .p_6()
                    .child(EmptyState::new(
                        IconName::GitCompare,
                        t("Compare two tables"),
                        t("Pick the target connection and table, then Compare. Cryo matches rows by primary key and shows changed rows, rows on one side only, and column differences."),
                    ))
                    .into_any_element();
            }
            Phase::Running(label) => {
                return h_flex()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .child(Spinner::new().id("compare-spinner").size(IconSize::Small))
                    .child(Label::new(label.clone()).color(Color::Muted))
                    .into_any_element();
            }
            Phase::Failed(error) => {
                return div()
                    .flex_1()
                    .p_6()
                    .child(EmptyState::new(
                        IconName::AlertTriangle,
                        t("Couldn't compare"),
                        error.clone(),
                    ))
                    .into_any_element();
            }
            _ => {}
        }
        let Some(report) = self.report.clone() else {
            return div().flex_1().into_any_element();
        };
        let count = self.detail_count(&report);
        let summary = self.render_summary(&report, cx);
        let body = if count == 0 {
            div()
                .flex_1()
                .p_6()
                .child(EmptyState::new(
                    IconName::CheckCircle,
                    t("Nothing here"),
                    match self.view {
                        View::Schema => t("Both tables have the same columns."),
                        View::Changed => t("No row differs between the two tables."),
                        View::OnlySource => t("Every source row exists in the target."),
                        View::OnlyTarget => t("Every target row exists in the source."),
                    },
                ))
                .into_any_element()
        } else {
            uniform_list(
                "compare-rows",
                count,
                cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(self.scroll.clone())
            .flex_1()
            .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .child(summary)
            .child(body)
            .into_any_element()
    }
}

impl Render for TableCompareItem {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let form = self.render_form(cx);
        let body = self.render_body(cx);
        v_flex()
            .id("table-compare")
            .key_context("TableCompare")
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .bg(colors.background)
            .child(form)
            .child(body)
    }
}
