use std::time::Duration;

use domain::NotificationLevel;
use gpui::ClipboardItem;
use ui::{ProgressBar, prelude::*};

use crate::{ResultsView, format::thousands};

struct PlanNode {
    depth: usize,
    icon: IconName,
    operation: &'static str,
    detail: &'static str,
    estimated: u64,
    actual: u64,
    cost: &'static str,
    ms: f32,
}

const PLANNING_MS: f32 = 0.84;
const INDEX_HINT: &str =
    "CREATE INDEX CONCURRENTLY users_active_idx ON public.users (id) WHERE deleted_at IS NULL;";

const NODES: [PlanNode; 6] = [
    PlanNode {
        depth: 0,
        icon: IconName::BarChart,
        operation: "HashAggregate",
        detail: "Group Key: u.country · Batches: 1 · Memory Usage: 48 kB",
        estimated: 40,
        actual: 38,
        cost: "5321.40..5321.80",
        ms: 3.84,
    },
    PlanNode {
        depth: 1,
        icon: IconName::SortDesc,
        operation: "Sort",
        detail: "Sort Key: (count(o.id)) DESC · Sort Method: quicksort · Memory: 412 kB",
        estimated: 12_480,
        actual: 12_480,
        cost: "5104.12..5135.32",
        ms: 6.71,
    },
    PlanNode {
        depth: 2,
        icon: IconName::GitBranch,
        operation: "Hash Join",
        detail: "Hash Cond: (o.user_id = u.id) · Join Type: Inner",
        estimated: 12_480,
        actual: 12_480,
        cost: "1250.00..4381.55",
        ms: 18.26,
    },
    PlanNode {
        depth: 3,
        icon: IconName::Table,
        operation: "Seq Scan on users u",
        detail: "Filter: (deleted_at IS NULL) · Rows Removed by Filter: 312",
        estimated: 9_800,
        actual: 12_480,
        cost: "0.00..1095.80",
        ms: 41.93,
    },
    PlanNode {
        depth: 3,
        icon: IconName::Hash,
        operation: "Hash",
        detail: "Buckets: 65536 · Batches: 1 · Memory Usage: 2,408 kB",
        estimated: 48_211,
        actual: 48_211,
        cost: "838.11..838.11",
        ms: 2.37,
    },
    PlanNode {
        depth: 4,
        icon: IconName::Key,
        operation: "Index Scan using orders_user_id_idx on orders o",
        detail: "Index Cond: (user_id IS NOT NULL) · Buffers: shared hit=4,812 read=96",
        estimated: 48_211,
        actual: 48_211,
        cost: "0.42..838.11",
        ms: 22.95,
    },
];

fn total_ms() -> f32 {
    NODES.iter().map(|node| node.ms).sum()
}

fn slowest() -> usize {
    NODES
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.ms.total_cmp(&b.1.ms))
        .map(|(ix, _)| ix)
        .unwrap_or(0)
}

fn node_text(node: &PlanNode) -> String {
    let indent = "      ".repeat(node.depth);
    let arrow = if node.depth == 0 { "" } else { "->  " };
    format!(
        "{indent}{arrow}{}  (cost={} rows={}) (actual time={:.2} rows={} loops=1)\n{indent}      {}",
        node.operation, node.cost, node.estimated, node.ms, node.actual, node.detail
    )
}

fn plan_text() -> String {
    let mut text: Vec<String> = NODES.iter().map(node_text).collect();
    text.push(format!("Planning Time: {PLANNING_MS:.3} ms"));
    text.push(format!("Execution Time: {:.3} ms", total_ms()));
    text.join("\n")
}

fn copy(cx: &mut App, text: String, body: &'static str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    session::notify(cx, NotificationLevel::Success, "Copied to clipboard", body);
}

fn stat(label: &'static str, value: String, color: Color) -> impl IntoElement {
    v_flex()
        .gap_0p5()
        .child(
            Label::new(label)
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

impl ResultsView {
    pub(crate) fn rerun_plan(&mut self, cx: &mut Context<Self>) {
        if self.plan_running {
            return;
        }
        self.plan_running = true;
        cx.notify();
        self.plan_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
            this.update(cx, |this, cx| {
                this.plan_running = false;
                session::notify(
                    cx,
                    NotificationLevel::Success,
                    "EXPLAIN ANALYZE finished",
                    format!("Execution time {:.2} ms · 6 plan nodes", total_ms()),
                );
                cx.notify();
            })
            .ok();
        }));
    }

    fn select_plan_node(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.plan_selected = (self.plan_selected != Some(ix)).then_some(ix);
        cx.notify();
    }

    pub(crate) fn render_plan(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let total = total_ms();
        let slowest = slowest();
        let max_ms = NODES.iter().map(|node| node.ms).fold(0.0f32, f32::max);
        let slow_node = &NODES[slowest];

        let summary = h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2p5()
            .gap_6()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(stat("Execution", format!("{total:.2} ms"), Color::Success))
            .child(stat(
                "Planning",
                format!("{PLANNING_MS:.2} ms"),
                Color::Default,
            ))
            .child(stat("Rows", thousands(38), Color::Default))
            .child(stat(
                "Buffers",
                "hit 4,812 · read 96".into(),
                Color::Default,
            ))
            .child(stat("Nodes", NODES.len().to_string(), Color::Default))
            .child(div().flex_1())
            .when(self.plan_running, |this| {
                this.child(
                    Spinner::new()
                        .id("plan-spinner")
                        .size(IconSize::Small)
                        .color(Color::Accent),
                )
            })
            .child(
                Button::new("plan-rerun", "Re-run ANALYZE")
                    .icon(IconName::RotateCcw)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .disabled(self.plan_running)
                    .on_click(cx.listener(|this, _, _, cx| this.rerun_plan(cx))),
            )
            .child(
                Button::new("plan-copy", "Copy plan")
                    .icon(IconName::Copy)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(|_, _, cx| {
                        copy(cx, plan_text(), "EXPLAIN ANALYZE output copied as text.")
                    }),
            );

        let rows = NODES.iter().enumerate().map(|(ix, node)| {
            let selected = self.plan_selected == Some(ix);
            let is_slowest = ix == slowest;
            let share = node.ms / total.max(0.001);
            let misestimate = node.actual as f32 / node.estimated.max(1) as f32;
            let view = weak.clone();
            let indent = px(node.depth as f32 * 22.);

            h_flex()
                .id(("plan-node", ix))
                .w_full()
                .px_3()
                .py_2()
                .gap_3()
                .rounded_md()
                .border_1()
                .border_color(if selected {
                    colors.border_focused
                } else {
                    gpui::transparent_black()
                })
                .when(selected, |this| this.bg(colors.element_selected))
                .hover(|style| style.bg(colors.element_hover))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.select_plan_node(ix, cx)))
                .context_menu(move |menu, _, _| {
                    let select = view.clone();
                    menu.header(node.operation)
                        .entry("Copy node", Some(IconName::Copy), move |_, cx| {
                            copy(cx, node_text(node), "Plan node copied.")
                        })
                        .entry("Copy plan as text", Some(IconName::FileText), |_, cx| {
                            copy(cx, plan_text(), "EXPLAIN ANALYZE output copied as text.")
                        })
                        .separator()
                        .entry("Highlight node", Some(IconName::Eye), move |_, cx| {
                            select
                                .update(cx, |this, cx| this.select_plan_node(ix, cx))
                                .ok();
                        })
                        .entry(
                            "Explain this node",
                            Some(IconName::Sparkles),
                            move |_, cx| {
                                session::notify(
                                    cx,
                                    NotificationLevel::Info,
                                    node.operation,
                                    format!(
                                        "{:.1}% of execution time, {} rows produced. {}",
                                        share * 100.,
                                        thousands(node.actual as usize),
                                        node.detail
                                    ),
                                )
                            },
                        )
                })
                .child(
                    h_flex()
                        .flex_none()
                        .w(indent + px(14.))
                        .h(px(28.))
                        .justify_end()
                        .when(node.depth > 0, |this| {
                            this.child(
                                div()
                                    .w(px(12.))
                                    .h(px(14.))
                                    .mb(px(14.))
                                    .border_l_1()
                                    .border_b_1()
                                    .rounded_bl(px(4.))
                                    .border_color(colors.border),
                            )
                        }),
                )
                .child(
                    div()
                        .flex_none()
                        .size(px(28.))
                        .rounded_md()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if is_slowest {
                            colors.warning.opacity(0.14)
                        } else {
                            colors.element
                        })
                        .child(
                            Icon::new(node.icon)
                                .size(IconSize::Small)
                                .color(if is_slowest {
                                    Color::Warning
                                } else {
                                    Color::Accent
                                }),
                        ),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(Label::new(node.operation).size(LabelSize::Small).semibold())
                                .when(is_slowest, |this| {
                                    this.child(
                                        Chip::new(
                                            "plan-slowest",
                                            format!("Slowest · {:.0}%", share * 100.),
                                        )
                                        .icon(IconName::AlertTriangle)
                                        .color(Color::Warning),
                                    )
                                })
                                .when(!(0.8..=1.2).contains(&misestimate), |this| {
                                    this.child(
                                        Chip::new(
                                            ("plan-estimate", ix),
                                            format!("rows ×{misestimate:.2}"),
                                        )
                                        .icon(IconName::Info)
                                        .color(Color::Info),
                                    )
                                }),
                        )
                        .child(
                            Label::new(node.detail)
                                .size(LabelSize::XSmall)
                                .color(Color::Muted)
                                .mono()
                                .truncate(),
                        ),
                )
                .child(
                    v_flex()
                        .flex_none()
                        .w(px(150.))
                        .gap_1()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    Label::new(format!("{:.2} ms", node.ms))
                                        .size(LabelSize::Small)
                                        .mono(),
                                )
                                .child(
                                    Label::new(format!("{:.1}%", share * 100.))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Placeholder)
                                        .mono(),
                                ),
                        )
                        .child(
                            ProgressBar::new(node.ms / max_ms.max(0.001))
                                .color(if is_slowest {
                                    Color::Warning
                                } else {
                                    Color::Accent
                                })
                                .height(px(4.)),
                        ),
                )
                .child(
                    v_flex()
                        .flex_none()
                        .w(px(170.))
                        .items_end()
                        .gap_0p5()
                        .child(
                            Label::new(format!(
                                "est {} · act {}",
                                thousands(node.estimated as usize),
                                thousands(node.actual as usize)
                            ))
                            .size(LabelSize::XSmall)
                            .mono(),
                        )
                        .child(
                            Label::new(format!("cost {}", node.cost))
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder)
                                .mono(),
                        ),
                )
        });

        let hint = h_flex()
            .id("plan-hint")
            .mx_3()
            .mb_3()
            .p_3()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(colors.warning.opacity(0.3))
            .bg(colors.warning.opacity(0.08))
            .context_menu(|menu, _, _| {
                menu.entry("Copy index suggestion", Some(IconName::Copy), |_, cx| {
                    copy(cx, INDEX_HINT.into(), "Index suggestion copied.")
                })
            })
            .child(
                Icon::new(IconName::Lightbulb)
                    .size(IconSize::Small)
                    .color(Color::Warning),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        div()
                            .text_size(LabelSize::Small.px())
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "{} takes {:.0}% of the execution time",
                                slow_node.operation,
                                slow_node.ms / total.max(0.001) * 100.
                            )),
                    )
                    .child(
                        div()
                            .text_size(LabelSize::XSmall.px())
                            .text_color(colors.text_muted)
                            .child(
                                "A partial index on active users would turn this into an index scan.",
                            ),
                    ),
            )
            .child(
                Button::new("plan-hint-copy", "Copy CREATE INDEX")
                    .icon(IconName::Copy)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .on_click(|_, _, cx| copy(cx, INDEX_HINT.into(), "Index suggestion copied.")),
            );

        v_flex()
            .size_full()
            .child(summary)
            .child(
                v_flex()
                    .id("plan-nodes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .gap_1()
                    .children(rows),
            )
            .child(hint)
            .into_any_element()
    }
}
