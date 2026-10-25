use domain::NotificationLevel;
use gpui::ClipboardItem;
use ui::prelude::*;

pub(crate) fn copy_to_clipboard(cx: &mut App, text: &str, what: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
    let preview: String = text
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect();
    session::notify(
        cx,
        NotificationLevel::Success,
        format!("{what} copied"),
        preview,
    );
}

pub(crate) fn copier(
    text: impl Into<SharedString>,
    what: &'static str,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let text = text.into();
    move |_, cx| copy_to_clipboard(cx, &text, what)
}

pub(crate) fn notice(
    level: NotificationLevel,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let title = title.into();
    let body = body.into();
    move |_, cx| session::notify(cx, level, title.clone(), body.clone())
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
