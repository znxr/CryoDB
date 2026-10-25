use domain::{ConnectionField, DriverInfo, Environment, NotificationLevel};
use gpui::ClipboardItem;
use ui::{ContextMenu, DriverMarkSize, Switch, Tag, prelude::*};

use crate::ConnectionDialog;

const ENVIRONMENTS: [Environment; 4] = [
    Environment::Production,
    Environment::Staging,
    Environment::Development,
    Environment::Local,
];

fn section(
    title: &'static str,
    description: &'static str,
    action: Option<AnyElement>,
    content: impl IntoElement,
    cx: &App,
) -> Div {
    v_flex()
        .w_full()
        .gap_3()
        .child(
            h_flex()
                .w_full()
                .gap_4()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(Label::new(title).semibold())
                        .child(
                            div()
                                .text_size(LabelSize::Small.px())
                                .text_color(cx.theme().colors.text_muted)
                                .child(description),
                        ),
                )
                .children(action.map(|action| div().flex_none().child(action))),
        )
        .child(content)
}

fn field_label(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().colors.text_muted)
        .child(text.into())
}

fn error_label(error: Option<SharedString>) -> Option<Label> {
    error.map(|error| {
        Label::new(error)
            .size(LabelSize::XSmall)
            .color(Color::Danger)
    })
}

fn field_menu(menu: ContextMenu, input: Entity<TextInput>, label: &'static str) -> ContextMenu {
    let copy = input.clone();
    let paste = input.clone();
    menu.header(label)
        .entry("Copy value", Some(IconName::Copy), move |_, cx| {
            let text = copy.read(cx).text().to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            session::notify(
                cx,
                NotificationLevel::Success,
                "Copied to clipboard",
                format!("{label} value copied."),
            );
        })
        .entry("Paste", Some(IconName::Paperclip), move |_, cx| {
            let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
                return;
            };
            let text = text.trim().to_string();
            paste.update(cx, |input, cx| {
                input.clear(cx);
                input.set_text(text, cx);
            });
        })
        .separator()
        .entry("Clear", Some(IconName::Close), move |_, cx| {
            input.update(cx, |input, cx| input.clear(cx))
        })
}

impl ConnectionDialog {
    pub(crate) fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let info = self.driver.info();

        v_flex()
            .id("connection-form")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_5()
            .gap_6()
            .child(self.render_driver_header(info, cx))
            .children(self.render_banner(cx))
            .child(section(
                "General",
                "How this connection appears across Cryo.",
                None,
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_start()
                    .child(self.render_input(
                        "Connection name",
                        self.fields.name.clone(),
                        self.name_error.clone(),
                        cx,
                    ))
                    .child(self.render_environment_picker(cx)),
                cx,
            ))
            .child(section(
                "Connection",
                "Endpoint and credentials used by the driver.",
                Some(
                    Button::new("import-url", "Import from URL")
                        .icon(IconName::Link)
                        .style(ButtonStyle::Ghost)
                        .size(ButtonSize::Compact)
                        .tooltip("Fill the form from a sample connection URL")
                        .on_click(cx.listener(|this, _, _, cx| this.import_url(cx)))
                        .into_any_element(),
                ),
                self.render_fields(info, cx),
                cx,
            ))
            .child(section(
                "Security",
                "Transport and secret storage options.",
                None,
                v_flex()
                    .gap_3()
                    .child(
                        Switch::new("switch-ssl", self.ssl)
                            .label("Require SSL / TLS")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ssl = !this.ssl;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("switch-ssh", self.ssh)
                            .label("Connect through SSH tunnel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ssh = !this.ssh;
                                cx.notify();
                            })),
                    )
                    .child(
                        Switch::new("switch-keychain", self.keychain)
                            .label("Store password in system keychain")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.keychain = !this.keychain;
                                cx.notify();
                            })),
                    ),
                cx,
            ))
            .child(self.render_url_preview(cx))
    }

    fn render_input(
        &self,
        label: &'static str,
        input: Entity<TextInput>,
        error: Option<SharedString>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let menu_input = input.clone();
        v_flex()
            .id(label)
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .child(field_label(label, cx))
            .child(input)
            .children(error_label(error))
            .context_menu(move |menu, _, _| field_menu(menu, menu_input.clone(), label))
    }

    fn render_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let banner = self.banner.as_ref()?;
        let (icon, color) = if banner.ok {
            (IconName::CheckCircle, Color::Success)
        } else {
            (IconName::XCircle, Color::Danger)
        };
        let tint = color.hsla(cx);
        let details = SharedString::from(format!("{}: {}", banner.title, banner.body));
        let weak = cx.entity().downgrade();
        Some(
            h_flex()
                .id("test-banner")
                .w_full()
                .gap_3()
                .p_3()
                .rounded_lg()
                .bg(tint.opacity(0.1))
                .border_1()
                .border_color(tint.opacity(0.4))
                .child(Icon::new(icon).size(IconSize::Medium).color(color))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(Label::new(banner.title.clone()).medium().color(color))
                        .child(
                            div()
                                .text_size(LabelSize::Small.px())
                                .text_color(Color::Muted.hsla(cx))
                                .child(banner.body.clone()),
                        ),
                )
                .child(
                    IconButton::new("banner-close", IconName::Close)
                        .size(ButtonSize::Compact)
                        .tooltip("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.banner = None;
                            cx.notify();
                        })),
                )
                .context_menu(move |menu, _, _| {
                    let details = details.clone();
                    let weak = weak.clone();
                    menu.header("Test result")
                        .entry("Copy details", Some(IconName::Copy), move |_, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(details.to_string()));
                            session::notify(
                                cx,
                                NotificationLevel::Success,
                                "Copied to clipboard",
                                details.clone(),
                            );
                        })
                        .entry("Dismiss", Some(IconName::Close), move |_, cx| {
                            weak.update(cx, |this, cx| {
                                this.banner = None;
                                cx.notify();
                            })
                            .ok();
                        })
                })
                .into_any_element(),
        )
    }

    fn render_driver_header(&self, info: &DriverInfo, cx: &App) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        h_flex()
            .w_full()
            .gap_3()
            .p_3()
            .rounded_lg()
            .bg(colors.element)
            .border_1()
            .border_color(colors.border)
            .child(domain_ui::driver_mark(self.driver, DriverMarkSize::Large))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(Label::new(info.name).size(LabelSize::Large).semibold())
                    .child(
                        div()
                            .text_size(LabelSize::Small.px())
                            .text_color(colors.text_muted)
                            .child(format!(
                                "{} database · {} dialect",
                                info.family.label(),
                                info.language.label()
                            )),
                    ),
            )
            .child(
                div().flex_none().child(match &self.editing {
                    Some(editing) => Tag::new(editing.status.label().to_uppercase())
                        .color(domain_ui::status_color(editing.status)),
                    None => Tag::new("DRIVER PREVIEW").color(Color::Accent),
                }),
            )
    }

    fn render_environment_picker(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let chips: Vec<_> = ENVIRONMENTS
            .into_iter()
            .map(|environment| {
                let selected = self.environment == environment;
                let color = domain_ui::environment_color(environment).hsla(cx);
                let weak = cx.entity().downgrade();
                h_flex()
                    .id(environment.label())
                    .flex_none()
                    .h(px(32.))
                    .px_2p5()
                    .gap_1p5()
                    .rounded_md()
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|this| {
                        if selected {
                            this.bg(color.opacity(0.14))
                                .border_color(color.opacity(0.5))
                                .text_color(color)
                        } else {
                            this.bg(colors.input)
                                .border_color(colors.border)
                                .text_color(colors.text_muted)
                                .hover(|style| style.text_color(colors.text))
                        }
                    })
                    .child(div().size(px(6.)).rounded_full().bg(color))
                    .child(environment.label())
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_environment(environment, cx)),
                    )
                    .context_menu(move |menu, _, _| {
                        let weak = weak.clone();
                        menu.header(environment.label())
                            .item(
                                ContextMenuItem::new("Use this environment")
                                    .checked(selected)
                                    .on_click(move |_, cx| {
                                        weak.update(cx, |this, cx| {
                                            this.select_environment(environment, cx)
                                        })
                                        .ok();
                                    }),
                            )
                            .entry("What does this mean?", Some(IconName::HelpCircle), move |_, cx| {
                                session::notify(
                                    cx,
                                    NotificationLevel::Info,
                                    format!("{} environment", environment.label()),
                                    match environment {
                                        Environment::Production => {
                                            "Destructive statements are blocked and results are read-only."
                                        }
                                        Environment::Staging => {
                                            "Writes are allowed but require confirmation."
                                        }
                                        Environment::Development | Environment::Local => {
                                            "No restrictions. Ideal for experiments."
                                        }
                                    },
                                );
                            })
                    })
            })
            .collect();

        v_flex()
            .flex_none()
            .gap_1p5()
            .child(field_label("Environment", cx))
            .child(h_flex().flex_wrap().gap_1().children(chips))
    }

    fn render_field(&self, field: ConnectionField, cx: &mut Context<Self>) -> AnyElement {
        let error = (field == self.endpoint_field())
            .then(|| self.endpoint_error.clone())
            .flatten();
        let input = self.render_input(field.label(), self.fields.get(field).clone(), error, cx);
        if field != ConnectionField::File {
            return input.into_any_element();
        }
        let file = self.fields.file.clone();
        let extension = if self.driver == domain::DriverKind::DuckDb {
            "duckdb"
        } else {
            "db"
        };
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_end()
            .child(input)
            .child(
                Button::new("browse-file", "Browse…")
                    .icon(IconName::FolderOpen)
                    .on_click(move |_, _, cx| {
                        let path = format!("~/data/local.{extension}");
                        file.update(cx, |input, cx| {
                            input.clear(cx);
                            input.set_text(path.clone(), cx);
                        });
                        session::notify(
                            cx,
                            NotificationLevel::Info,
                            "File selected",
                            format!("{path} (native file picker is simulated in this preview)"),
                        );
                    }),
            )
            .into_any_element()
    }

    fn render_fields(&self, info: &DriverInfo, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut list = info.fields.iter().copied().peekable();
        while let Some(current) = list.next() {
            let row = match (current, list.peek().copied()) {
                (ConnectionField::Host, Some(ConnectionField::Port)) => {
                    list.next();
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_start()
                        .child(self.render_field(ConnectionField::Host, cx))
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .child(self.render_field(ConnectionField::Port, cx)),
                        )
                }
                (ConnectionField::User, Some(ConnectionField::Password)) => {
                    list.next();
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_start()
                        .child(self.render_field(ConnectionField::User, cx))
                        .child(self.render_field(ConnectionField::Password, cx))
                }
                (other, _) => h_flex().w_full().child(self.render_field(other, cx)),
            };
            rows.push(row.into_any_element());
        }
        v_flex().gap_3().children(rows)
    }

    fn render_url_preview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let url = SharedString::from(self.url(cx));
        let copied = url.clone();
        let menu_url = url.clone();

        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                Label::new("Connection URL")
                    .size(LabelSize::Small)
                    .medium()
                    .color(Color::Muted),
            )
            .child(
                h_flex()
                    .id("url-preview")
                    .w_full()
                    .h(px(34.))
                    .pl_3()
                    .pr_1()
                    .gap_2()
                    .rounded_md()
                    .bg(colors.input)
                    .border_1()
                    .border_color(colors.border_variant)
                    .child(Icon::new(IconName::Terminal).size(IconSize::XSmall))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .font_mono(cx)
                            .text_size(px(12.))
                            .text_color(cx.theme().syntax.string)
                            .child(url),
                    )
                    .child(
                        IconButton::new("copy-url", IconName::Copy)
                            .size(ButtonSize::Compact)
                            .tooltip("Copy URL")
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copied.to_string(),
                                ));
                                session::notify(
                                    cx,
                                    NotificationLevel::Success,
                                    "Connection URL copied",
                                    copied.clone(),
                                );
                            }),
                    )
                    .context_menu(move |menu, _, _| {
                        let url = menu_url.clone();
                        menu.header("Connection URL").entry(
                            "Copy URL",
                            Some(IconName::Copy),
                            move |_, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                                session::notify(
                                    cx,
                                    NotificationLevel::Success,
                                    "Connection URL copied",
                                    url.clone(),
                                );
                            },
                        )
                    }),
            )
    }
}
