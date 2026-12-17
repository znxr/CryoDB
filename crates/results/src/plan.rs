use domain::{ConnectionId, ResultSet};
use session::{Session, db::Plan};
use ui::{EmptyState, prelude::*};

use crate::{
    ResultsView,
    clipboard::copy_to_clipboard,
    format::thousands,
    plan_tree::{PlanNode, compact_number, parse_plan},
};

pub(crate) struct PlanRequest {
    pub(crate) connection: ConnectionId,
    pub(crate) sql: SharedString,
}

pub(crate) enum PlanState {
    Ready(Plan),
    Failed(SharedString),
}

fn timing(text: &str, label: &str) -> Option<String> {
    text.lines().find_map(|line| {
        line.trim()
            .strip_prefix(label)
            .map(|value| value.trim().to_string())
    })
}

fn is_hot(line: &str) -> bool {
    let line =
        line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '>' | '`' | '|'));
    line.starts_with("Seq Scan")
        || (line.starts_with("SCAN ") && !line.contains(" USING "))
        || line.contains("type: ALL")
        || line.split('|').any(|cell| cell.trim() == "ALL")
}

fn stat(label: &'static str, value: String, color: Color) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            Label::new(t(label))
                .size(LabelSize::XSmall)
                .color(Color::Placeholder),
        )
        .child(
            Label::new(value)
                .size(LabelSize::Small)
                .color(color)
                .semibold()
                .mono(),
        )
}

fn render_nodes(nodes: &[PlanNode], cx: &App) -> Vec<AnyElement> {
    let colors = cx.theme().colors;
    let total = nodes
        .iter()
        .filter(|node| node.depth == 0)
        .filter_map(|node| node.cost)
        .sum::<f64>();
    let heaviest = nodes
        .iter()
        .filter_map(|node| node.own_cost)
        .fold(0., f64::max);
    nodes
        .iter()
        .enumerate()
        .map(|(ix, node)| {
            let hot = is_hot(&node.title);
            let costly = total > 0.
                && nodes.len() > 1
                && node.own_cost.is_some_and(|own| own > 0. && own >= heaviest);
            let share = node
                .own_cost
                .filter(|_| total > 0.)
                .map(|own| (own / total).clamp(0., 1.) as f32);
            let figure = |label: &'static str, value: Option<f64>, unit: &'static str| {
                div()
                    .w(rems_from_px(96.))
                    .flex_none()
                    .children(value.map(|value| {
                        Label::new(format!("{label} {}{unit}", compact_number(value)))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .mono()
                    }))
            };
            let title = SharedString::from(node.title.clone());
            let copy = title.clone();
            v_flex()
                .id(("plan-node", ix))
                .w_full()
                .py_0p5()
                .pr_2()
                .pl(px(8. + node.depth as f32 * 20.))
                .rounded_sm()
                .when(hot, |this| this.bg(colors.warning.opacity(0.08)))
                .hover(|style| style.bg(colors.element_hover))
                .context_menu(move |menu, _, _| {
                    let copy = copy.clone();
                    menu.entry(t("Copy line"), Some(IconName::Copy), move |_, cx| {
                        copy_to_clipboard(cx, copy.to_string())
                    })
                })
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .child(
                            Icon::new(if node.depth == 0 {
                                IconName::Zap
                            } else {
                                IconName::CornerDownLeft
                            })
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Label::new(title)
                                    .size(LabelSize::Small)
                                    .color(if hot {
                                        Color::Warning
                                    } else if costly {
                                        Color::Accent
                                    } else {
                                        Color::Default
                                    })
                                    .mono()
                                    .truncate(),
                            ),
                        )
                        .child(figure(t("rows"), node.rows, ""))
                        .child(figure("cost", node.cost, ""))
                        .child(figure("", node.actual_ms, " ms"))
                        .child(
                            div()
                                .w(rems_from_px(90.))
                                .h(px(4.))
                                .flex_none()
                                .rounded_full()
                                .when(share.is_some(), |this| this.bg(colors.element))
                                .children(share.map(|share| {
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(share.max(0.02)))
                                        .bg(if costly {
                                            colors.accent
                                        } else {
                                            colors.text_muted
                                        })
                                })),
                        ),
                )
                .children(node.details.iter().map(|detail| {
                    div().pl(px(22.)).child(
                        Label::new(detail.clone())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted)
                            .mono()
                            .truncate(),
                    )
                }))
                .into_any_element()
        })
        .collect()
}

impl ResultsView {
    pub fn explain(
        &mut self,
        connection: ConnectionId,
        sql: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.plan_request = Some(PlanRequest {
            connection,
            sql: sql.into(),
        });
        self.plan = None;
        self.plan_running = false;
        self.set_tab(crate::results_view::ResultsTab::Plan, cx);
        self.rerun_plan(cx);
    }

    pub(crate) fn rerun_plan(&mut self, cx: &mut Context<Self>) {
        if self.plan_running {
            return;
        }
        let Some(request) = self.plan_request.as_ref() else {
            return;
        };
        let (connection, sql) = (request.connection, request.sql.to_string());
        self.plan_running = true;
        cx.notify();
        let explain =
            Session::global(cx).update(cx, |session, cx| session.explain(connection, sql, cx));
        self.plan_task = Some(cx.spawn(async move |this, cx| {
            let result = explain.await;
            this.update(cx, |this, cx| {
                this.plan = Some(match result {
                    Ok(plan) => PlanState::Ready(plan),
                    Err(error) => PlanState::Failed(SharedString::from(error.to_string())),
                });
                this.plan_running = false;
                cx.notify();
            })
            .ok();
        }));
    }

    fn render_plan_toolbar(
        &self,
        plan: Option<&Plan>,
        has_tree: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = cx.theme().colors;
        let text = plan.map(|plan| plan.text.clone());
        let lines = plan.map_or(0, |plan| plan.text.lines().count());
        let planning = text
            .as_deref()
            .and_then(|text| timing(text, "Planning Time:"));
        let execution = text
            .as_deref()
            .and_then(|text| timing(text, "Execution Time:"));
        h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2p5()
            .gap_6()
            .border_b_1()
            .border_color(colors.border_variant)
            .when_some(execution, |this, value| {
                this.child(stat("Execution", value, Color::Success))
            })
            .when_some(planning, |this, value| {
                this.child(stat("Planning", value, Color::Default))
            })
            .when_some(plan, |this, plan| {
                this.child(stat("Lines", thousands(lines), Color::Default))
                    .when(plan.rows.row_count() > 0, |this| {
                        this.child(stat(
                            "Rows",
                            thousands(plan.rows.row_count()),
                            Color::Default,
                        ))
                    })
            })
            .child(div().flex_1())
            .when(self.plan_running, |this| {
                this.child(
                    Spinner::new()
                        .id("plan-spinner")
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
            })
            .when(has_tree, |this| {
                this.child(
                    Button::new(
                        "plan-view",
                        if self.plan_as_text {
                            t("Show as tree")
                        } else {
                            t("Show as text")
                        },
                    )
                    .icon(IconName::ListTree)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.plan_as_text = !this.plan_as_text;
                        cx.notify();
                    })),
                )
            })
            .child(
                Button::new("plan-rerun", t("Re-run EXPLAIN"))
                    .icon(IconName::RotateCcw)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .disabled(self.plan_running || self.plan_request.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.rerun_plan(cx))),
            )
            .when_some(text, |this, text| {
                this.child(
                    Button::new("plan-copy", t("Copy plan"))
                        .icon(IconName::Copy)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .on_click(move |_, _, cx| copy_to_clipboard(cx, text.to_string())),
                )
            })
    }

    pub(crate) fn render_plan(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let plan = match &self.plan {
            Some(PlanState::Ready(plan)) => plan,
            Some(PlanState::Failed(message)) if !self.plan_running => {
                return v_flex()
                    .size_full()
                    .child(self.render_plan_toolbar(None, false, cx))
                    .child(EmptyState::new(
                        IconName::AlertTriangle,
                        t("EXPLAIN failed"),
                        message.clone(),
                    ))
                    .into_any_element();
            }
            _ if self.plan_running => {
                return h_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(Spinner::new().id("plan-loading").size(IconSize::Small))
                    .child(
                        Label::new(t("Running EXPLAIN…"))
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .into_any_element();
            }
            _ => {
                return EmptyState::new(
                    IconName::Zap,
                    t("No plan yet"),
                    t("Explain a statement to see its query plan here."),
                )
                .into_any_element();
            }
        };

        let tree = parse_plan(&plan.text);
        if let Some(nodes) = tree.as_ref().filter(|_| !self.plan_as_text) {
            return v_flex()
                .size_full()
                .child(self.render_plan_toolbar(Some(plan), true, cx))
                .child(
                    v_flex()
                        .id("plan-tree")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_2()
                        .children(render_nodes(nodes, cx)),
                )
                .into_any_element();
        }
        let lines = plan.text.lines().enumerate().map(|(ix, line)| {
            let hot = is_hot(line);
            let line = SharedString::from(line.to_string());
            h_flex()
                .id(("plan-line", ix))
                .w_full()
                .px_2()
                .rounded_sm()
                .when(hot, |this| this.bg(colors.warning.opacity(0.08)))
                .hover(|style| style.bg(colors.element_hover))
                .context_menu({
                    let line = line.clone();
                    let text = plan.text.clone();
                    move |menu, _, _| {
                        let line = line.clone();
                        let text = text.clone();
                        menu.entry(t("Copy line"), Some(IconName::Copy), move |_, cx| {
                            copy_to_clipboard(cx, line.trim().to_string())
                        })
                        .entry(
                            t("Copy plan"),
                            Some(IconName::Copy),
                            move |_, cx| copy_to_clipboard(cx, text.to_string()),
                        )
                    }
                })
                .child(
                    Label::new(line)
                        .size(LabelSize::Small)
                        .color(if hot { Color::Warning } else { Color::Default })
                        .mono(),
                )
        });

        v_flex()
            .size_full()
            .child(self.render_plan_toolbar(Some(plan), tree.is_some(), cx))
            .child(
                v_flex()
                    .id("plan-lines")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .children(lines),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::is_hot;

    #[test]
    fn full_scans_are_hot_across_engines() {
        assert!(is_hot("`--SCAN big"));
        assert!(is_hot(
            "  ->  Seq Scan on orders  (cost=0.00..1.50 rows=50 width=8)"
        ));
        assert!(is_hot("| 1 | SIMPLE | orders | ALL | NULL |"));
        assert!(!is_hot("`--SCAN big USING COVERING INDEX idx_city"));
        assert!(!is_hot("|--SEARCH big USING INTEGER PRIMARY KEY (rowid=?)"));
    }
}
