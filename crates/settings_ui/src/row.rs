use domain::NotificationLevel;
use gpui::{AnyElement, ClipboardItem};
use settings::Settings;
use ui::prelude::*;

pub(crate) struct SettingRow {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub control: AnyElement,
    pub stacked: bool,
    pub reset: Option<fn(&mut Settings)>,
}

impl SettingRow {
    pub(crate) fn new(
        key: &'static str,
        label: &'static str,
        description: &'static str,
        control: impl IntoElement,
    ) -> Self {
        Self {
            key,
            label,
            description,
            control: control.into_any_element(),
            stacked: false,
            reset: None,
        }
    }

    pub(crate) fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    pub(crate) fn reset(mut self, reset: fn(&mut Settings)) -> Self {
        self.reset = Some(reset);
        self
    }

    pub(crate) fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.label.to_lowercase().contains(query)
            || self.description.to_lowercase().contains(query)
            || self.key.contains(query)
    }

    pub(crate) fn render(self, cx: &App) -> AnyElement {
        let colors = &cx.theme().colors;
        let key = self.key;
        let label = self.label;
        let reset = self.reset;
        let header = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                div()
                    .text_size(LabelSize::Default.px())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(colors.text)
                    .child(label),
            )
            .child(
                div()
                    .text_size(LabelSize::Small.px())
                    .line_height(px(16.))
                    .text_color(colors.text_muted)
                    .child(self.description),
            );
        let body = if self.stacked {
            v_flex()
                .w_full()
                .gap_3()
                .child(header)
                .child(div().w_full().min_w_0().child(self.control))
        } else {
            h_flex().w_full().gap_6().child(header).child(
                h_flex()
                    .flex_none()
                    .justify_end()
                    .min_w(px(40.))
                    .child(self.control),
            )
        };
        body.id(SharedString::from(format!("setting-{key}")))
            .w_full()
            .py_3()
            .border_b_1()
            .border_color(colors.border_variant)
            .context_menu(move |menu, _, _| {
                let menu = menu.header(label);
                let menu = match reset {
                    Some(reset) => menu.entry(
                        "Reset to default",
                        Some(IconName::RotateCcw),
                        move |_, cx| {
                            Settings::update(cx, reset);
                            session::notify(
                                cx,
                                NotificationLevel::Info,
                                "Setting reset",
                                format!("{label} was restored to its default value."),
                            );
                        },
                    ),
                    None => menu,
                };
                menu.entry("Copy setting ID", Some(IconName::Copy), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(key.to_string()));
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        "Copied setting ID",
                        format!("{key} is on the clipboard."),
                    );
                })
                .entry("Copy link", Some(IconName::Link), move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "cryo://settings/{key}"
                    )));
                })
                .separator()
                .entry("Learn more", Some(IconName::HelpCircle), move |_, cx| {
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        label,
                        "Documentation for this setting arrives with the first public build.",
                    );
                })
            })
            .into_any_element()
    }
}
