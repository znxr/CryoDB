use std::sync::Arc;

use domain::{ChatRole, ToolStatus};
use serde_json::Value;
use ui::prelude::*;

use crate::{
    panel::AssistantPanel,
    thread::{OutputView, Part},
};

const LIMIT: usize = 3;

pub(crate) struct Step<'a> {
    pub tool: &'a str,
    pub table: Option<String>,
    pub ok: bool,
    pub rows: bool,
    pub chartable: bool,
}

pub(crate) fn followups(steps: &[Step<'_>], sql_code: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let quiet = !steps.iter().any(|step| step.tool != "list_tables");
    let mut push = |text: String| {
        if !out.contains(&text) {
            out.push(text);
        }
    };
    let ran = |name: &str| steps.iter().any(|step| step.tool == name && step.ok);
    if steps.iter().enumerate().any(|(index, step)| {
        !step.ok
            && !steps[index + 1..]
                .iter()
                .any(|later| later.ok && later.tool == step.tool)
    }) {
        push(t("Try a different way around that error").to_string());
    }
    if let Some(table) =
        steps
            .iter()
            .rev()
            .filter(|step| step.ok)
            .find_map(|step| match step.tool {
                "describe_table" | "sample_rows" | "open_table" | "import_file" => {
                    step.table.clone()
                }
                _ => None,
            })
    {
        if !ran("sample_rows") {
            push(ui::tf("Show a few sample rows from {}", &[&table]));
        }
        push(ui::tf(
            "Which columns of {} should have an index?",
            &[&table],
        ));
        push(ui::tf("Find duplicate rows in {}", &[&table]));
    }
    if ran("write_query") {
        push(t("Show me the rows that changed").to_string());
    }
    if ran("explain_query") {
        push(t("Rewrite the query so it runs faster").to_string());
    }
    if steps
        .iter()
        .any(|step| step.ok && step.rows && step.tool == "run_query")
    {
        push(t("Explain what these results tell me").to_string());
        if !ran("show_chart")
            && steps
                .iter()
                .any(|step| step.ok && step.chartable && step.tool == "run_query")
        {
            push(t("Draw a chart of these results").to_string());
        }
        if !ran("export_results") {
            push(t("Save these results to Excel").to_string());
        }
        if !ran("open_in_editor") {
            push(t("Open this query in the editor").to_string());
        }
    }
    if ran("show_chart") {
        push(t("Explain what this chart shows").to_string());
        if !ran("export_results") {
            push(t("Save this data to Excel").to_string());
        }
    }
    if sql_code && !ran("run_query") && !ran("write_query") {
        push(t("Run this query and show the results").to_string());
        push(t("Explain this query step by step").to_string());
    }
    if steps
        .iter()
        .any(|step| step.ok && step.tool.starts_with("diagram_"))
    {
        if !ran("diagram_area") {
            push(t("Group the related tables into areas").to_string());
        }
        if !ran("diagram_note") {
            push(t("Add a note explaining the main tables").to_string());
        }
    }
    if ran("list_tables") && quiet && !sql_code {
        push(t("Which tables are the largest?").to_string());
        push(t("Summarize how these tables relate").to_string());
    }
    out.truncate(LIMIT);
    out
}

fn chartable(columns: &[SharedString], rows: &[Vec<SharedString>]) -> bool {
    columns.len() >= 2
        && rows.len() >= 2
        && (1..columns.len()).any(|column| {
            rows.iter().all(|row| {
                row.get(column).is_some_and(|cell| {
                    cell.as_ref() == "NULL" || cell.trim().parse::<f64>().is_ok()
                })
            })
        })
}

fn table_argument(arguments: &str) -> Option<String> {
    let value: Value = serde_json::from_str(arguments).ok()?;
    let table = value.get("table")?.as_str()?.trim();
    (!table.is_empty() && table.chars().count() <= 80 && !table.chars().any(char::is_control))
        .then(|| table.to_string())
}

impl AssistantPanel {
    fn current_followups(&self, cx: &App) -> Vec<String> {
        if self.is_generating() || self.mention.is_some() || !self.composer.read(cx).is_empty() {
            return Vec::new();
        }
        let Some(message) = self
            .active_thread()
            .and_then(|thread| thread.messages.last())
            .filter(|message| message.role == ChatRole::Assistant)
        else {
            return Vec::new();
        };
        let mut sql_code = false;
        let steps: Vec<Step<'_>> = message
            .parts
            .iter()
            .filter_map(|part| match part {
                Part::Tool(tool) => Some(Step {
                    tool: &tool.call.tool,
                    table: table_argument(&tool.call.arguments),
                    ok: tool.call.status == ToolStatus::Succeeded,
                    rows: matches!(tool.output, Some(OutputView::Table(_))),
                    chartable: match &tool.output {
                        Some(OutputView::Table(table)) => chartable(&table.columns, &table.rows),
                        _ => false,
                    },
                }),
                Part::Code(code) => {
                    sql_code |= code.language.eq_ignore_ascii_case("sql");
                    None
                }
                _ => None,
            })
            .collect();
        followups(&steps, sql_code)
    }

    pub(crate) fn render_followups(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let items = self.current_followups(cx);
        if items.is_empty() {
            return None;
        }
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let chips = items.into_iter().enumerate().map(|(ix, text)| {
            let send: Arc<str> = Arc::from(text.as_str());
            let weak = weak.clone();
            div()
                .id(("assistant-followup", ix))
                .flex_none()
                .max_w_full()
                .px_2p5()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.element)
                .cursor_pointer()
                .hover(|style| style.bg(colors.element_hover).border_color(colors.border))
                .overflow_hidden()
                .child(
                    Label::new(text)
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                )
                .on_click(move |_, _, cx| {
                    let text = send.clone();
                    weak.update(cx, |this, cx| this.submit(text, cx)).ok();
                })
        });
        Some(
            h_flex()
                .id("assistant-followups")
                .w_full()
                .flex_wrap()
                .gap_1()
                .pb_1()
                .children(chips)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, table: Option<&str>, ok: bool, rows: bool) -> Step<'static> {
        Step {
            tool: Box::leak(tool.to_string().into_boxed_str()),
            table: table.map(str::to_string),
            ok,
            rows,
            chartable: rows,
        }
    }

    #[test]
    fn retried_failures_are_not_reported() {
        let out = followups(
            &[
                step("show_chart", None, false, false),
                step("show_chart", None, true, false),
            ],
            false,
        );
        assert_eq!(out[0], "Explain what this chart shows");
    }

    #[test]
    fn numeric_results_offer_a_chart() {
        let out = followups(&[step("run_query", None, true, true)], false);
        assert_eq!(out[1], "Draw a chart of these results");
        let cells = |row: &[&str]| {
            row.iter()
                .map(|cell| SharedString::from(cell.to_string()))
                .collect::<Vec<_>>()
        };
        let columns = cells(&["country", "total"]);
        assert!(chartable(
            &columns,
            &[cells(&["ar", "3"]), cells(&["uy", "NULL"])]
        ));
        assert!(!chartable(
            &columns,
            &[cells(&["ar", "x"]), cells(&["uy", "2"])]
        ));
        assert!(!chartable(&columns, &[cells(&["ar", "3"])]));
    }

    #[test]
    fn described_tables_suggest_table_follow_ups() {
        let out = followups(
            &[step("describe_table", Some("orders"), true, false)],
            false,
        );
        assert_eq!(out.len(), 3);
        assert!(out[0].contains("orders"));
    }

    #[test]
    fn plain_sql_answers_offer_to_run_it() {
        let out = followups(&[], true);
        assert_eq!(
            out,
            vec![
                String::from("Run this query and show the results"),
                String::from("Explain this query step by step"),
            ]
        );
    }

    #[test]
    fn nothing_to_suggest_for_plain_answers() {
        assert!(followups(&[], false).is_empty());
    }

    #[test]
    fn table_arguments_are_bounded() {
        assert_eq!(
            table_argument(r#"{"table":"orders"}"#),
            Some(String::from("orders"))
        );
        assert_eq!(table_argument(r#"{"table":"a\nb"}"#), None);
        assert_eq!(table_argument("nope"), None);
    }
}
