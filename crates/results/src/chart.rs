use std::{f32::consts::TAU, sync::Arc};

use domain::{Chart, ChartKind};
use gpui::{Bounds, Hsla, PathBuilder, Pixels, canvas, fill, point, relative, size};
use ui::prelude::*;

const LINE_HEIGHT: f32 = 168.;
const PIE_SIZE: f32 = 148.;
const LABEL_WIDTH: f32 = 128.;
const VALUE_WIDTH: f32 = 64.;
const ARC_STEP: f32 = 0.05;

fn palette(cx: &App) -> [Hsla; 6] {
    let colors = cx.theme().colors;
    [
        colors.accent,
        colors.info,
        colors.success,
        colors.warning,
        colors.danger,
        colors.text_accent,
    ]
}

fn color(colors: &[Hsla; 6], index: usize) -> Hsla {
    let base = colors[index % colors.len()];
    if index < colors.len() {
        base
    } else {
        base.opacity(0.55)
    }
}

pub fn compact_number(value: f64) -> String {
    let magnitude = value.abs();
    let (scaled, suffix) = match magnitude {
        m if m >= 1e12 => (value / 1e12, "T"),
        m if m >= 1e9 => (value / 1e9, "B"),
        m if m >= 1e6 => (value / 1e6, "M"),
        m if m >= 1e4 => (value / 1e3, "K"),
        _ => (value, ""),
    };
    let text = if scaled.fract() == 0. || scaled.abs() >= 100. {
        format!("{scaled:.0}")
    } else if scaled.abs() >= 10. {
        format!("{scaled:.1}")
    } else {
        format!("{scaled:.2}")
    };
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    format!("{text}{suffix}")
}

pub fn chart_text(chart: &Chart) -> String {
    let mut lines = vec![
        std::iter::once(String::from("label"))
            .chain(chart.series.iter().map(|series| series.name.to_string()))
            .collect::<Vec<_>>()
            .join("\t"),
    ];
    for (row, label) in chart.labels.iter().enumerate() {
        let mut cells = vec![label.to_string()];
        cells.extend(chart.series.iter().map(|series| {
            series
                .values
                .get(row)
                .copied()
                .unwrap_or_default()
                .to_string()
        }));
        lines.push(cells.join("\t"));
    }
    lines.join("\n")
}

fn legend(chart: &Chart, colors: &[Hsla; 6]) -> Option<AnyElement> {
    (chart.series.len() > 1).then(|| {
        h_flex()
            .flex_wrap()
            .gap_3()
            .children(chart.series.iter().enumerate().map(|(index, series)| {
                h_flex()
                    .gap_1p5()
                    .child(div().size_2().rounded_full().bg(color(colors, index)))
                    .child(
                        Label::new(series.name.to_string())
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    )
            }))
            .into_any_element()
    })
}

fn bars(chart: &Chart, colors: &[Hsla; 6], cx: &App) -> AnyElement {
    let theme = cx.theme().colors;
    let peak = chart
        .series
        .iter()
        .flat_map(|series| series.values.iter())
        .fold(0f64, |peak, value| peak.max(value.abs()));
    let grouped = chart.series.len() > 1;
    let rows = chart.labels.iter().enumerate().map(|(row, label)| {
        let bars = chart.series.iter().enumerate().map(|(index, series)| {
            let value = series.values.get(row).copied().unwrap_or_default();
            let share = if peak > 0. {
                (value.abs() / peak) as f32
            } else {
                0.
            };
            let tint = if value < 0. {
                theme.danger
            } else {
                color(colors, index)
            };
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    div().flex_1().min_w_0().child(
                        div()
                            .h(px(if grouped { 7. } else { 12. }))
                            .w(relative(share.max(0.004)))
                            .rounded_sm()
                            .bg(tint),
                    ),
                )
                .child(
                    div().w(px(VALUE_WIDTH)).flex_none().text_right().child(
                        Label::new(compact_number(value))
                            .size(LabelSize::XSmall)
                            .color(Color::Muted),
                    ),
                )
        });
        h_flex()
            .w_full()
            .gap_2()
            .py_0p5()
            .child(
                div()
                    .w(px(LABEL_WIDTH))
                    .flex_none()
                    .overflow_hidden()
                    .child(
                        Label::new(label.to_string())
                            .size(LabelSize::XSmall)
                            .truncate(),
                    ),
            )
            .child(v_flex().flex_1().min_w_0().gap_0p5().children(bars))
    });
    v_flex()
        .w_full()
        .gap_0p5()
        .children(rows)
        .into_any_element()
}

fn bounds_of(chart: &Chart) -> (f64, f64) {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for value in chart.series.iter().flat_map(|series| series.values.iter()) {
        low = low.min(*value);
        high = high.max(*value);
    }
    if !low.is_finite() {
        return (0., 1.);
    }
    if low > 0. && low < high * 0.5 {
        low = 0.;
    }
    if (high - low).abs() < f64::EPSILON {
        let pad = high.abs().max(1.) * 0.5;
        return (low - pad, high + pad);
    }
    (low, high)
}

fn line(chart: Arc<Chart>, colors: [Hsla; 6], cx: &App) -> AnyElement {
    let theme = cx.theme().colors;
    let grid = theme.border_variant;
    let (low, high) = bounds_of(&chart);
    let painted = chart.clone();
    let plot = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            for step in 0..=3 {
                let y = bounds.origin.y + px(height * step as f32 / 3.);
                window.paint_quad(fill(
                    Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(1.))),
                    grid,
                ));
            }
            let count = painted.labels.len();
            let x_at = |index: usize| {
                if count <= 1 {
                    width / 2.
                } else {
                    width * index as f32 / (count - 1) as f32
                }
            };
            let y_at = |value: f64| {
                let share = ((value - low) / (high - low)) as f32;
                height - share.clamp(0., 1.) * height
            };
            for (index, series) in painted.series.iter().enumerate() {
                let tint = color(&colors, index);
                let points = series
                    .values
                    .iter()
                    .enumerate()
                    .map(|(ix, value)| {
                        point(
                            bounds.origin.x + px(x_at(ix)),
                            bounds.origin.y + px(y_at(*value)),
                        )
                    })
                    .collect::<Vec<_>>();
                if points.len() > 1 {
                    let mut builder = PathBuilder::stroke(px(2.));
                    builder.move_to(points[0]);
                    for point in &points[1..] {
                        builder.line_to(*point);
                    }
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, tint);
                    }
                }
                if points.len() <= 24 {
                    for center in &points {
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(center.x - px(2.5), center.y - px(2.5)),
                                    size(px(5.), px(5.)),
                                ),
                                tint,
                            )
                            .corner_radii(px(2.5)),
                        );
                    }
                }
            }
        },
    )
    .w_full()
    .h(px(LINE_HEIGHT));
    let axis = |text: String| {
        Label::new(text)
            .size(LabelSize::XSmall)
            .color(Color::Placeholder)
    };
    let first = chart
        .labels
        .first()
        .map(|label| label.to_string())
        .unwrap_or_default();
    let last = chart
        .labels
        .last()
        .map(|label| label.to_string())
        .unwrap_or_default();
    let middle = chart
        .labels
        .get(chart.labels.len() / 2)
        .filter(|_| chart.labels.len() > 2)
        .map(|label| label.to_string())
        .unwrap_or_default();
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    v_flex()
                        .h(px(LINE_HEIGHT))
                        .flex_none()
                        .justify_between()
                        .items_end()
                        .child(axis(compact_number(high)))
                        .child(axis(compact_number((high + low) / 2.)))
                        .child(axis(compact_number(low))),
                )
                .child(div().flex_1().min_w_0().px_1().child(plot)),
        )
        .child(
            h_flex()
                .w_full()
                .pl_8()
                .justify_between()
                .child(axis(first))
                .child(axis(middle))
                .child(axis(last)),
        )
        .into_any_element()
}

fn pie(chart: Arc<Chart>, colors: [Hsla; 6], cx: &App) -> AnyElement {
    let surface = cx.theme().colors.elevated;
    let values = chart
        .series
        .first()
        .map(|series| series.values.clone())
        .unwrap_or_default();
    let total: f64 = values.iter().sum();
    let slices = values.clone();
    let plot = canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, _| {
            if total <= 0. {
                return;
            }
            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.;
            let center = point(
                bounds.origin.x + bounds.size.width / 2.,
                bounds.origin.y + bounds.size.height / 2.,
            );
            let mut start = -TAU / 4.;
            for (index, value) in slices.iter().enumerate() {
                let sweep = (*value / total) as f32 * TAU;
                if sweep <= 0. {
                    continue;
                }
                let steps = ((sweep / ARC_STEP).ceil() as usize).max(2);
                let mut points = vec![center];
                for step in 0..=steps {
                    let angle = start + sweep * step as f32 / steps as f32;
                    points.push(point(
                        center.x + px(radius * angle.cos()),
                        center.y + px(radius * angle.sin()),
                    ));
                }
                let mut builder = PathBuilder::fill();
                builder.add_polygon(&points, true);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color(&colors, index));
                }
                start += sweep;
            }
            let hole = radius * 0.55;
            window.paint_quad(
                fill(
                    Bounds::new(
                        point(center.x - px(hole), center.y - px(hole)),
                        size(px(hole * 2.), px(hole * 2.)),
                    ),
                    surface,
                )
                .corner_radii(px(hole)),
            );
        },
    )
    .size(px(PIE_SIZE))
    .flex_none();
    let rows = chart.labels.iter().enumerate().map(|(index, label)| {
        let value = values.get(index).copied().unwrap_or_default();
        let share = if total > 0. { value / total * 100. } else { 0. };
        h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .size_2()
                    .rounded_full()
                    .bg(color(&colors, index)),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Label::new(label.to_string())
                        .size(LabelSize::XSmall)
                        .truncate(),
                ),
            )
            .child(
                Label::new(format!("{share:.1}%"))
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(
                div().w(px(VALUE_WIDTH)).flex_none().text_right().child(
                    Label::new(compact_number(value))
                        .size(LabelSize::XSmall)
                        .color(Color::Placeholder),
                ),
            )
    });
    h_flex()
        .w_full()
        .gap_4()
        .items_center()
        .flex_wrap()
        .child(plot)
        .child(
            v_flex()
                .flex_1()
                .min_w(px(160.))
                .max_w(px(360.))
                .gap_1()
                .children(rows),
        )
        .into_any_element()
}

pub fn render_chart(chart: Arc<Chart>, cx: &App) -> AnyElement {
    let colors = palette(cx);
    let theme = cx.theme().colors;
    let body = match chart.kind {
        ChartKind::Bar => bars(&chart, &colors, cx),
        ChartKind::Line => line(chart.clone(), colors, cx),
        ChartKind::Pie => pie(chart.clone(), colors, cx),
    };
    v_flex()
        .w_full()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(theme.border_variant)
        .bg(theme.elevated)
        .child(
            Label::new(chart.title.to_string())
                .size(LabelSize::Small)
                .weight(FontWeight::MEDIUM),
        )
        .children(legend(&chart, &colors))
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use domain::ChartSeries;

    use super::*;

    #[test]
    fn numbers_are_compact() {
        assert_eq!(compact_number(0.), "0");
        assert_eq!(compact_number(12.5), "12.5");
        assert_eq!(compact_number(1234.), "1234");
        assert_eq!(compact_number(45_600.), "45.6K");
        assert_eq!(compact_number(-2_500_000.), "-2.5M");
        assert_eq!(compact_number(0.123), "0.12");
    }

    #[test]
    fn chart_data_copies_as_tsv() {
        let chart = Chart {
            kind: ChartKind::Line,
            title: Arc::from("t"),
            labels: vec![Arc::from("a"), Arc::from("b")],
            series: vec![ChartSeries {
                name: Arc::from("n"),
                values: vec![1., 2.5],
            }],
        };
        assert_eq!(chart_text(&chart), "label\tn\na\t1\nb\t2.5");
        assert_eq!(bounds_of(&chart), (0., 2.5));
    }
}
