use std::sync::Arc;

use domain::{Chart, ChartKind, ChartSeries};
use ui::{EmptyState, SegmentedControl, prelude::*};

use crate::{
    ResultsView,
    chart::{compact_number, render_chart},
    clipboard::copy_to_clipboard,
    format::thousands,
    pivot::{Aggregate, MAX_GROUPS, Pivot, PivotSpec, number, pivot, pivot_text},
};

const BAR_ROWS: usize = 40;
const PIE_SLICES: usize = 10;
const SAMPLE_ROWS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ChartView {
    #[default]
    Bar,
    Line,
    Pie,
    Table,
}

const VIEWS: [(ChartView, &str); 4] = [
    (ChartView::Bar, "Bars"),
    (ChartView::Line, "Line"),
    (ChartView::Pie, "Pie"),
    (ChartView::Table, "Pivot table"),
];

#[derive(Clone, Default)]
pub(crate) struct ChartSetup {
    pub view: ChartView,
    pub label: Option<usize>,
    pub value: Option<usize>,
    pub split: Option<usize>,
    pub aggregate: Option<Aggregate>,
    cache: Option<(CacheKey, Arc<Pivot>)>,
}

type CacheKey = (PivotSpec, usize, usize, usize);

pub(crate) fn chart_for(pivot: &Pivot, view: ChartView, title: &str) -> (Chart, bool) {
    let (kind, limit) = match view {
        ChartView::Line => (ChartKind::Line, MAX_GROUPS),
        ChartView::Pie => (ChartKind::Pie, usize::MAX),
        ChartView::Bar | ChartView::Table => (ChartKind::Bar, BAR_ROWS),
    };
    let cut = pivot.labels.len() > limit;
    let keep = pivot.labels.len().min(limit);
    let mut labels: Vec<Arc<str>> = pivot.labels[..keep].to_vec();
    let mut series: Vec<ChartSeries> = pivot
        .series
        .iter()
        .map(|series| ChartSeries {
            name: series.name.clone(),
            values: series.values[..keep.min(series.values.len())].to_vec(),
        })
        .collect();
    if kind == ChartKind::Pie {
        series.truncate(1);
        if let Some(first) = series.first_mut() {
            let mut slices: Vec<(Arc<str>, f64)> = labels
                .iter()
                .cloned()
                .zip(first.values.iter().map(|value| value.max(0.)))
                .collect();
            slices.sort_by(|left, right| right.1.total_cmp(&left.1));
            if slices.len() > PIE_SLICES {
                let rest: f64 = slices[PIE_SLICES - 1..].iter().map(|slice| slice.1).sum();
                slices.truncate(PIE_SLICES - 1);
                slices.push((Arc::from(t("Other")), rest));
            }
            labels = slices.iter().map(|slice| slice.0.clone()).collect();
            first.values = slices.iter().map(|slice| slice.1).collect();
        }
    }
    (
        Chart {
            kind,
            title: Arc::from(title),
            labels,
            series,
        },
        cut,
    )
}

impl ResultsView {
    fn chart_spec(&self) -> Option<PivotSpec> {
        let result = self.result.as_ref()?;
        let columns = result.columns();
        if columns.is_empty() {
            return None;
        }
        let sample = result.row_count().min(SAMPLE_ROWS);
        let numeric = |column: usize| {
            columns[column].ty.is_numeric()
                || (sample > 0
                    && (0..sample).all(|row| {
                        let value = result.value(row, column);
                        matches!(value, domain::Value::Null) || number(&value).is_some()
                    })
                    && (0..sample)
                        .any(|row| !matches!(result.value(row, column), domain::Value::Null)))
        };
        let valid = |column: Option<usize>| column.filter(|column| *column < columns.len());
        let label = valid(self.chart.label).unwrap_or_else(|| {
            (0..columns.len())
                .find(|column| !columns[*column].ty.is_numeric())
                .unwrap_or(0)
        });
        let found = valid(self.chart.value)
            .or_else(|| (0..columns.len()).find(|column| *column != label && numeric(*column)));
        let aggregate = self.chart.aggregate.unwrap_or(match found {
            Some(_) => Aggregate::Sum,
            None => Aggregate::Count,
        });
        Some(PivotSpec {
            label,
            value: found.unwrap_or(label),
            split: valid(self.chart.split).filter(|column| *column != label),
            aggregate,
        })
    }

    pub fn show_chart(&mut self, cx: &mut Context<Self>) {
        self.set_tab(crate::results_view::ResultsTab::Chart, cx);
    }

    pub(crate) fn chart_data(&mut self) -> Option<(PivotSpec, Arc<Pivot>)> {
        let spec = self.chart_spec()?;
        let result = self.result.clone()?;
        let rows = self.all_rows();
        let order = self
            .order
            .as_ref()
            .map_or(0, |order| Arc::as_ptr(order) as *const () as usize);
        let key: CacheKey = (
            spec.clone(),
            Arc::as_ptr(&result) as *const () as usize,
            rows.len,
            order,
        );
        if let Some((cached, pivot)) = self.chart.cache.as_ref()
            && *cached == key
        {
            return Some((spec, pivot.clone()));
        }
        let data = Arc::new(pivot(
            result.as_ref(),
            (0..rows.len).map(|row| rows.data_row(row)),
            &spec,
        ));
        self.chart.cache = Some((key, data.clone()));
        Some((spec, data))
    }

    fn column_select(
        &self,
        id: &'static str,
        title: &'static str,
        current: Option<usize>,
        optional: bool,
        apply: fn(&mut Self, Option<usize>),
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let names: Vec<SharedString> = self
            .result
            .as_ref()
            .map(|result| {
                result
                    .columns()
                    .iter()
                    .map(|column| SharedString::from(column.name.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let shown = current
            .and_then(|column| names.get(column).cloned())
            .unwrap_or_else(|| SharedString::from(t("None")));
        let pick = move |weak: gpui::WeakEntity<Self>, column: Option<usize>| {
            move |_: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| {
                    apply(this, column);
                    cx.notify();
                })
                .ok();
            }
        };
        let none = optional.then(|| {
            SelectOption::new(t("None"))
                .selected(current.is_none())
                .on_select(pick(weak.clone(), None))
        });
        let options = names.into_iter().enumerate().map(|(column, name)| {
            SelectOption::new(name)
                .selected(current == Some(column))
                .on_select(pick(weak.clone(), Some(column)))
        });
        h_flex()
            .gap_1()
            .child(
                Label::new(t(title))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                Select::new(id, shown)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Outlined)
                    .options(none.into_iter().chain(options)),
            )
    }

    fn render_chart_controls(
        &self,
        spec: &PivotSpec,
        data: &Arc<Pivot>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let selected = VIEWS
            .iter()
            .position(|(view, _)| *view == self.chart.view)
            .unwrap_or(0);
        let views = VIEWS
            .iter()
            .fold(
                SegmentedControl::new("chart-views")
                    .size(ButtonSize::Compact)
                    .selected(selected),
                |control, (_, label)| control.option(t(label), None),
            )
            .on_select({
                let weak = weak.clone();
                move |index, _, cx| {
                    if let Some((view, _)) = VIEWS.get(index).copied() {
                        weak.update(cx, |this, cx| {
                            this.chart.view = view;
                            cx.notify();
                        })
                        .ok();
                    }
                }
            });
        let summarize = Select::new("chart-aggregate", t(spec.aggregate.label()))
            .size(ButtonSize::Compact)
            .style(ButtonStyle::Outlined)
            .options(Aggregate::ALL.into_iter().map(|aggregate| {
                let weak = weak.clone();
                SelectOption::new(t(aggregate.label()))
                    .selected(aggregate == spec.aggregate)
                    .on_select(move |_, cx| {
                        weak.update(cx, |this, cx| {
                            this.chart.aggregate = Some(aggregate);
                            cx.notify();
                        })
                        .ok();
                    })
            }));
        let label_name = self
            .result
            .as_ref()
            .and_then(|result| result.columns().get(spec.label))
            .map(|column| column.name.to_string())
            .unwrap_or_default();
        let copy = data.clone();
        h_flex()
            .w_full()
            .flex_none()
            .px_3()
            .py_2()
            .gap_3()
            .flex_wrap()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(views)
            .child(self.column_select(
                "chart-label",
                "Labels",
                Some(spec.label),
                false,
                |this, column| this.chart.label = column,
                cx,
            ))
            .child(self.column_select(
                "chart-value",
                "Values",
                Some(spec.value),
                false,
                |this, column| this.chart.value = column,
                cx,
            ))
            .child(self.column_select(
                "chart-split",
                "Split by",
                spec.split,
                true,
                |this, column| this.chart.split = column,
                cx,
            ))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        Label::new(t("Summarize"))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(summarize),
            )
            .child(div().flex_1())
            .child(
                Button::new("chart-copy", t("Copy data"))
                    .icon(IconName::Copy)
                    .size(ButtonSize::Compact)
                    .style(ButtonStyle::Ghost)
                    .on_click(move |_, _, cx| {
                        copy_to_clipboard(cx, pivot_text(&copy, &label_name));
                    }),
            )
    }

    fn render_pivot_table(&self, spec: &PivotSpec, data: &Pivot, cx: &App) -> AnyElement {
        let colors = cx.theme().colors;
        let label_name = self
            .result
            .as_ref()
            .and_then(|result| result.columns().get(spec.label))
            .map(|column| column.name.to_string())
            .unwrap_or_default();
        let totals =
            data.series.len() > 1 && matches!(spec.aggregate, Aggregate::Sum | Aggregate::Count);
        let head = |text: String, right: bool| {
            div()
                .w(rems_from_px(if right { 110. } else { 220. }))
                .flex_none()
                .px_2()
                .when(right, |this| this.text_right())
                .child(
                    Label::new(text)
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .truncate(),
                )
        };
        let cell = |text: String, right: bool, color: Color| {
            div()
                .w(rems_from_px(if right { 110. } else { 220. }))
                .flex_none()
                .px_2()
                .when(right, |this| this.text_right())
                .child(
                    Label::new(text)
                        .size(LabelSize::Small)
                        .mono()
                        .color(color)
                        .truncate(),
                )
        };
        let header = h_flex()
            .h(rems_from_px(28.))
            .flex_none()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(head(label_name, false))
            .children(
                data.series
                    .iter()
                    .map(|series| head(series.name.to_string(), true)),
            )
            .when(totals, |this| {
                this.child(head(String::from(t("Total")), true))
            });
        let rows = data.labels.iter().enumerate().map(|(row, label)| {
            let values: Vec<f64> = data
                .series
                .iter()
                .map(|series| series.values.get(row).copied().unwrap_or(0.))
                .collect();
            let total: f64 = values.iter().sum();
            h_flex()
                .h(rems_from_px(26.))
                .flex_none()
                .border_b_1()
                .border_color(colors.border_variant.opacity(0.4))
                .child(cell(label.to_string(), false, Color::Default))
                .children(
                    values
                        .into_iter()
                        .map(|value| cell(compact_number(value), true, Color::Default)),
                )
                .when(totals, |this| {
                    this.child(cell(compact_number(total), true, Color::Accent))
                })
        });
        div()
            .id("chart-pivot")
            .size_full()
            .overflow_scroll()
            .child(v_flex().p_2().child(header).children(rows))
            .into_any_element()
    }

    pub(crate) fn render_chart_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some((spec, data)) = self.chart_data() else {
            return EmptyState::new(
                IconName::BarChart,
                t("Nothing to chart yet"),
                t("Run a query that returns rows, then pick what to draw."),
            )
            .into_any_element();
        };
        let loaded = self.filtered_rows();
        let title = {
            let names = |column: usize| {
                self.result
                    .as_ref()
                    .and_then(|result| result.columns().get(column))
                    .map(|column| column.name.to_string())
                    .unwrap_or_default()
            };
            match spec.aggregate {
                Aggregate::Count => tf("Rows by {}", &[&names(spec.label)]),
                _ => tf("{} by {}", &[&names(spec.value), &names(spec.label)]),
            }
        };
        let (chart, cut) = chart_for(&data, self.chart.view, &title);
        let mut notes = vec![tf("From the {} rows loaded", &[&thousands(loaded)])];
        if data.skipped > 0 {
            notes.push(tf(
                "{} values that are not numbers were left out",
                &[&thousands(data.skipped)],
            ));
        }
        if data.truncated || (cut && self.chart.view != ChartView::Table) {
            notes.push(String::from(t("only the first groups are shown")));
        }
        let body = if data.labels.is_empty() || data.series.is_empty() {
            EmptyState::new(
                IconName::BarChart,
                t("No numbers to draw"),
                t("Pick a Values column with numbers, or summarize with Count."),
            )
            .into_any_element()
        } else if self.chart.view == ChartView::Table {
            self.render_pivot_table(&spec, &data, cx)
        } else {
            div()
                .id("chart-scroll")
                .size_full()
                .overflow_y_scroll()
                .p_3()
                .child(render_chart(Arc::new(chart), cx))
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(self.render_chart_controls(&spec, &data, cx))
            .child(div().flex_1().min_h_0().child(body))
            .child(
                div().flex_none().px_3().py_1().child(
                    Label::new(notes.join(" · "))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted)
                        .truncate(),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(groups: usize) -> Pivot {
        Pivot {
            labels: (0..groups)
                .map(|index| Arc::from(format!("g{index}")))
                .collect(),
            series: vec![ChartSeries {
                name: Arc::from("total"),
                values: (0..groups).map(|index| index as f64 - 1.).collect(),
            }],
            truncated: false,
            skipped: 0,
        }
    }

    #[test]
    fn bars_are_capped_and_pies_keep_the_largest_slices() {
        let (bars, cut) = chart_for(&data(60), ChartView::Bar, "t");
        assert!(cut);
        assert_eq!(bars.labels.len(), BAR_ROWS);
        assert_eq!(bars.series[0].values.len(), BAR_ROWS);
        let (pie, cut) = chart_for(&data(60), ChartView::Pie, "t");
        assert!(!cut);
        assert_eq!(pie.kind, ChartKind::Pie);
        assert_eq!(pie.labels.len(), PIE_SLICES);
        assert_eq!(pie.labels[0].as_ref(), "g59");
        assert_eq!(pie.labels.last().unwrap().as_ref(), "Other");
        assert!(pie.series[0].values.iter().all(|value| *value >= 0.));
        let (line, cut) = chart_for(&data(3), ChartView::Line, "t");
        assert!(!cut);
        assert_eq!(line.kind, ChartKind::Line);
        assert_eq!(line.labels.len(), 3);
    }
}
