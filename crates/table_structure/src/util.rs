use std::sync::Arc;

use actions::workspace::OpenSql;
use domain::{ConnectionId, DriverKind};
use gpui::{Action, ClipboardItem};
use ui::prelude::*;

pub(crate) fn copier(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) + 'static {
    let text = text.into();
    move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))
}

pub(crate) fn draft(
    connection: ConnectionId,
    title: impl Into<SharedString>,
    sql: impl Into<SharedString>,
) -> Box<dyn Action> {
    OpenSql {
        connection: Some(connection),
        title: title.into(),
        sql: sql.into(),
    }
    .boxed_clone()
}

pub(crate) fn unqualified(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

pub(crate) fn split_qualified(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or(("", name))
}

pub(crate) fn quote_ident(driver: DriverKind, name: &str) -> String {
    match driver {
        DriverKind::MySql | DriverKind::MariaDb => format!("`{}`", name.replace('`', "``")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub(crate) fn qualified_ident(driver: DriverKind, schema: &str, table: &str) -> String {
    if schema.is_empty() {
        quote_ident(driver, table)
    } else {
        format!(
            "{}.{}",
            quote_ident(driver, schema),
            quote_ident(driver, table)
        )
    }
}

pub(crate) fn join(items: &[Arc<str>], separator: &str) -> String {
    items
        .iter()
        .map(|item| item.as_ref())
        .collect::<Vec<_>>()
        .join(separator)
}

pub(crate) fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, ch) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(crate) fn parse_size(text: &str) -> f64 {
    let mut parts = text.split_whitespace();
    let Some(number) = parts.next().and_then(|n| n.parse::<f64>().ok()) else {
        return 0.;
    };
    let unit = parts.next().unwrap_or("bytes").to_ascii_lowercase();
    let factor = match unit.as_str() {
        "kb" | "kib" => 1024.,
        "mb" | "mib" => 1024. * 1024.,
        "gb" | "gib" => 1024. * 1024. * 1024.,
        "tb" | "tib" => 1024. * 1024. * 1024. * 1024.,
        _ => 1.,
    };
    number * factor
}

pub(crate) fn percent(fraction: f64) -> String {
    format!("{:.1}%", fraction * 100.)
}

pub(crate) fn header_cell(label: &'static str, width: Option<Pixels>) -> Div {
    let cell = div().flex_none().overflow_hidden().child(
        Label::new(label)
            .size(LabelSize::XSmall)
            .color(Color::Muted)
            .medium(),
    );
    match width {
        Some(width) => cell.w(width),
        None => cell.flex_1().min_w_0(),
    }
}

pub(crate) fn cell(width: Option<Pixels>) -> Div {
    let cell = h_flex().flex_none().gap_1().overflow_hidden();
    match width {
        Some(width) => cell.w(width),
        None => cell.flex_1().min_w_0(),
    }
}

pub(crate) fn header_row(cx: &App) -> Div {
    let colors = &cx.theme().colors;
    h_flex()
        .flex_none()
        .w_full()
        .h(px(28.))
        .px_4()
        .gap_3()
        .bg(colors.grid_header)
        .border_b_1()
        .border_color(colors.grid_border)
}

pub(crate) fn row_base(id: impl Into<ElementId>, selected: bool, cx: &App) -> Stateful<Div> {
    let colors = cx.theme().colors;
    h_flex()
        .id(id)
        .flex_none()
        .w_full()
        .min_h(px(34.))
        .px_4()
        .gap_3()
        .border_b_1()
        .border_color(colors.grid_border)
        .when(selected, |this| this.bg(colors.grid_row_selected))
        .hover(move |this| {
            if selected {
                this
            } else {
                this.bg(colors.grid_row_hover)
            }
        })
}

pub(crate) fn card(cx: &App) -> Div {
    let colors = &cx.theme().colors;
    v_flex()
        .gap_2()
        .p_3()
        .rounded_lg()
        .bg(colors.surface)
        .border_1()
        .border_color(colors.border_variant)
}

pub(crate) fn card_title(title: impl Into<SharedString>, icon: IconName) -> Div {
    h_flex()
        .gap_2()
        .pb_1()
        .child(Icon::new(icon).size(IconSize::Small).color(Color::Muted))
        .child(Label::new(title).size(LabelSize::Small).semibold())
}
