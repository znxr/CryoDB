use gpui::ClickEvent;
use ui::{KeyValueRow, ProgressBar, prelude::*};

use crate::{
    item::{Maintenance, TableStructureItem},
    util::{card, card_title, copier, parse_size, percent, thousands},
};

fn kv(id: &'static str, key: &'static str, value: impl Into<SharedString>) -> Stateful<Div> {
    let value = value.into();
    let copy_text = SharedString::from(format!("{key}: {value}"));
    let copy_value = value.clone();
    div()
        .id(id)
        .context_menu(move |menu, _, _| {
            menu.header(key)
                .entry(
                    t("Copy value"),
                    Some(IconName::Copy),
                    copier(copy_value.clone()),
                )
                .entry(
                    t("Copy row"),
                    Some(IconName::Copy),
                    copier(copy_text.clone()),
                )
        })
        .child(KeyValueRow::new(key, value).key_width(px(130.)).mono())
}

fn size_bar(label: &'static str, size: &str, fraction: f64, color: Color) -> Div {
    h_flex()
        .w_full()
        .gap_3()
        .child(
            div()
                .w(px(70.))
                .flex_none()
                .child(Label::new(label).size(LabelSize::Small).color(Color::Muted)),
        )
        .child(
            div().flex_1().min_w_0().child(
                ProgressBar::new(fraction as f32)
                    .color(color)
                    .height(px(8.)),
            ),
        )
        .child(
            div()
                .w(px(80.))
                .flex_none()
                .text_right()
                .child(Label::new(size.to_string()).size(LabelSize::Small).mono()),
        )
        .child(
            div().w(px(52.)).flex_none().text_right().child(
                Label::new(percent(fraction))
                    .size(LabelSize::XSmall)
                    .mono()
                    .color(Color::Muted),
            ),
        )
}

impl TableStructureItem {
    fn maintenance_button(&self, kind: Maintenance, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let (id, label, icon) = match kind {
            Maintenance::Vacuum => ("stats-vacuum", t("Vacuum"), IconName::Wand),
            Maintenance::Analyze => ("stats-analyze", t("Analyze"), IconName::Activity),
        };
        if self.maintenance == Some(kind) {
            return h_flex()
                .h(ButtonSize::Compact.height())
                .px_2()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .child(Spinner::new().size(IconSize::XSmall).id(id))
                .child(Label::new(format!("{}…", t(kind.label()))).size(LabelSize::Small))
                .into_any_element();
        }
        Button::new(id, label)
            .icon(icon)
            .size(ButtonSize::Compact)
            .disabled(self.maintenance.is_some() || self.maintenance_statement(kind, cx).is_none())
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.run_maintenance(kind, cx)),
            )
            .into_any_element()
    }

    pub(crate) fn render_stats(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let stats = self.structure.stats.clone();
        let table = parse_size(&stats.table_size);
        let index = parse_size(&stats.index_size);
        let toast = parse_size(&stats.toast_size);
        let sum = (table + index + toast).max(1.);
        let tuples = (stats.live_tuples + stats.dead_tuples).max(1);
        let dead_ratio = stats.dead_tuples as f64 / tuples as f64;
        let scans = (stats.seq_scans + stats.index_scans).max(1);
        let index_ratio = stats.index_scans as f64 / scans as f64;
        let dead_color = if dead_ratio > 0.2 {
            Color::Danger
        } else if dead_ratio > 0.05 {
            Color::Warning
        } else {
            Color::Success
        };

        let stacked = h_flex()
            .w_full()
            .h(px(12.))
            .rounded_md()
            .overflow_hidden()
            .bg(colors.element)
            .child(
                div()
                    .h_full()
                    .w(relative((table / sum) as f32))
                    .bg(colors.accent),
            )
            .child(
                div()
                    .h_full()
                    .w(relative((index / sum) as f32))
                    .bg(colors.info),
            )
            .child(
                div()
                    .h_full()
                    .w(relative((toast / sum) as f32))
                    .bg(colors.warning),
            );

        let tracked = self.tracks_index_usage(cx);
        let vacuum = self.maintenance_button(Maintenance::Vacuum, cx);
        let analyze = self.maintenance_button(Maintenance::Analyze, cx);

        v_flex()
            .id("structure-stats")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(
                h_flex()
                    .w_full()
                    .gap_4()
                    .items_start()
                    .child(
                        card(cx)
                            .flex_1()
                            .min_w_0()
                            .child(card_title(t("Tuples"), IconName::Hash))
                            .child(kv(
                                "kv-rows",
                                t("Rows estimate"),
                                thousands(stats.rows_estimate),
                            ))
                            .when(tracked, |this| {
                                this.child(kv(
                                    "kv-live",
                                    t("Live tuples"),
                                    thousands(stats.live_tuples),
                                ))
                                .child(kv(
                                    "kv-dead",
                                    t("Dead tuples"),
                                    thousands(stats.dead_tuples),
                                ))
                            }),
                    )
                    .child(if tracked {
                        card(cx)
                            .flex_1()
                            .min_w_0()
                            .child(card_title(t("Access"), IconName::Activity))
                            .child(kv("kv-seq", t("Sequential scans"), thousands(stats.seq_scans)))
                            .child(kv("kv-idx", t("Index scans"), thousands(stats.index_scans)))
                            .child(kv("kv-idx-ratio", t("Index usage"), percent(index_ratio)))
                            .child(
                                ProgressBar::new(index_ratio as f32)
                                    .color(Color::Accent)
                                    .height(px(6.)),
                            )
                            .into_any_element()
                    } else {
                        card(cx)
                            .flex_1()
                            .min_w_0()
                            .child(card_title(t("Access"), IconName::Activity))
                            .child(
                                Label::new(
                                    t("This database does not record how often tables and indexes are scanned."),
                                )
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                            )
                            .into_any_element()
                    }),
            )
            .child(
                card(cx)
                    .child(
                        h_flex()
                            .w_full()
                            .child(card_title(t("Size breakdown"), IconName::HardDrive))
                            .child(div().flex_1())
                            .child(
                                Label::new(tf("{} total", &[&stats.total_size]))
                                    .size(LabelSize::Small)
                                    .mono()
                                    .color(Color::Muted),
                            ),
                    )
                    .child(stacked)
                    .child(size_bar(
                        t("Table"),
                        &stats.table_size,
                        table / sum,
                        Color::Accent,
                    ))
                    .child(size_bar(
                        t("Indexes"),
                        &stats.index_size,
                        index / sum,
                        Color::Info,
                    ))
                    .when(tracked, |this| {
                        this.child(size_bar(
                            "TOAST",
                            &stats.toast_size,
                            toast / sum,
                            Color::Warning,
                        ))
                    }),
            )
            .when(tracked, |this| {
                this.child(card(cx).child(card_title(t("Bloat"), IconName::Gauge)).child(
                    h_flex()
                        .gap_3()
                        .child(
                            div().flex_1().min_w_0().child(
                                ProgressBar::new(dead_ratio as f32)
                                    .color(dead_color)
                                    .height(px(8.)),
                            ),
                        )
                        .child(
                            Label::new(tf("{} dead", &[&percent(dead_ratio)]))
                                .size(LabelSize::Small)
                                .mono()
                                .color(dead_color),
                        ),
                ))
            })
            .child(
                card(cx)
                    .child(card_title(t("Maintenance"), IconName::Wrench))
                    .child(kv(
                        "kv-vacuum",
                        t("Last vacuum"),
                        stats.last_vacuum.to_string(),
                    ))
                    .child(kv(
                        "kv-analyze",
                        t("Last analyze"),
                        stats.last_analyze.to_string(),
                    ))
                    .child(h_flex().gap_2().pt_1().child(vacuum).child(analyze)),
            )
    }
}
