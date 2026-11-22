use actions::workspace::{NewConnection, OpenDemo};
use domain::NotificationLevel;
use gpui::{
    DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, PathPromptOptions, Task, img,
};
use session::Session;
use session::storage::CryoDbSource;
use settings::{Density, Settings};
use ui::{SegmentedControl, prelude::*};

use crate::changelog::Release;

const WIDTH: f32 = 720.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Welcome,
    Appearance,
    Start,
}

pub struct Welcome {
    step: Step,
    importing: bool,
    imported: Option<SharedString>,
    task: Option<Task<()>>,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for Welcome {}

impl Focusable for Welcome {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Welcome {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            step: Step::Welcome,
            importing: false,
            imported: None,
            task: None,
            focus_handle: cx.focus_handle(),
        }
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        crate::mark_seen(cx);
        cx.emit(DismissEvent);
    }

    fn import(&mut self, source: Option<CryoDbSource>, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        self.importing = true;
        cx.notify();
        let task =
            Session::global(cx).update(cx, |session, cx| session.import_from_cryodb(source, cx));
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.importing = false;
                this.imported = Some(match result {
                    Ok(report) => {
                        let summary = ui::tf(
                            "Imported from CryoDB. Connections: {} · Saved queries: {} · History: {}",
                            &[
                                &report.connections_added,
                                &report.saved_queries_added,
                                &report.history_added,
                            ],
                        );
                        let mut left_out = Vec::new();
                        if report.history_beyond_cap > 0 {
                            left_out.push(if report.history_beyond_cap == 1 {
                                t("1 older history entry").to_string()
                            } else {
                                ui::tf("{} older history entries", &[&report.history_beyond_cap])
                            });
                        }
                        if report.history_unmatched > 0 {
                            left_out.push(if report.history_unmatched == 1 {
                                t("1 history entry without a saved connection").to_string()
                            } else {
                                ui::tf("{} history entries without a saved connection", &[&report.history_unmatched])
                            });
                        }
                        if report.unsupported_connections > 0 {
                            left_out.push(if report.unsupported_connections == 1 {
                                t("1 connection to a database Cryo does not support").to_string()
                            } else {
                                ui::tf("{} connections to databases Cryo does not support", &[&report.unsupported_connections])
                            });
                        }
                        let mut text = format!("{summary}.");
                        if !left_out.is_empty() {
                            text.push('\n');
                            text.push_str(&ui::tf("Not imported: {}.", &[&left_out.join(" · ")]));
                        }
                        if report.keyring_unavailable {
                            text.push('\n');
                            text.push_str(t(
                                "The system keyring is not available, so imported passwords are kept only until Cryo closes.",
                            ));
                        }
                        text.into()
                    }
                    Err(error) => {
                        session::notify(
                            cx,
                            NotificationLevel::Error,
                            t("Couldn't import from CryoDB"),
                            error.to_string(),
                        );
                        t("The import failed. See notifications for details.").into()
                    }
                });
                cx.notify();
            })
            .ok();
        }));
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("Import").into()),
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |this, cx| match CryoDbSource::in_folder(&path) {
                Some(source) => this.import(Some(source), cx),
                None => {
                    this.imported = Some(
                        t("That folder has no CryoDB settings. Pick the folder that holds favorites.toml or settings.toml.")
                            .into(),
                    );
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.step {
            Step::Welcome => v_flex()
                .items_center()
                .gap_3()
                .py_6()
                .child(img("images/logo.png").size(rems_from_px(84.)))
                .child(Label::new(t("Welcome to Cryo")).size(LabelSize::Large).medium())
                .child(
                    div()
                        .max_w(rems_from_px(460.))
                        .text_center()
                        .text_color(cx.theme().colors.text_muted)
                        .child(
                            t("A fast database client for PostgreSQL, MySQL, MariaDB, SQLite, SQL Server and more, with Cryo AI built in. Two quick choices and you are ready."),
                        ),
                )
                .into_any_element(),
            Step::Appearance => {
                let settings = Settings::get(cx).appearance.clone();
                let density = match settings.density {
                    Density::Compact => 0,
                    Density::Comfortable => 1,
                };
                v_flex()
                    .gap_4()
                    .child(Label::new(t("Pick a look")).size(LabelSize::Large).medium())
                    .child(settings_ui::theme_cards(&settings.theme, cx))
                    .child(
                        h_flex()
                            .items_start()
                            .gap_6()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(Label::new(t("Accent")).size(LabelSize::Small).color(Color::Muted))
                                    .child(settings_ui::accent_swatches(settings.accent, cx)),
                            )
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(Label::new(t("Language")).size(LabelSize::Small).color(Color::Muted))
                                    .child(settings_ui::language_select(
                                        "welcome-language",
                                        Settings::get(cx),
                                    )),
                            )
                            .child(
                                v_flex()
                                    .gap_1p5()
                                    .child(Label::new(t("Density")).size(LabelSize::Small).color(Color::Muted))
                                    .child(
                                        SegmentedControl::new("welcome-density")
                                            .option(t("Compact"), None)
                                            .option(t("Comfortable"), None)
                                            .selected(density)
                                            .on_select(|index, _, cx| {
                                                Settings::update(cx, |settings| {
                                                    settings.appearance.density = if index == 0 {
                                                        Density::Compact
                                                    } else {
                                                        Density::Comfortable
                                                    }
                                                })
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        Label::new(t("You can change all of this later in Settings › Appearance."))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                    )
                    .into_any_element()
            }
            Step::Start => {
                let cryodb = session::Session::cryodb_source().is_some();
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(Label::new(t("Get started")).size(LabelSize::Large).medium())
                    .child(start_card(
                        "welcome-new",
                        IconName::Plug,
                        t("Add a connection"),
                        t("Host, socket, URL or a database file. Passwords stay in your system keyring."),
                        cx.listener(|this, _, window, cx| {
                            this.finish(cx);
                            window.dispatch_action(Box::new(NewConnection), cx);
                        }),
                        cx,
                    ))
                    .child(start_card(
                        "welcome-demo",
                        IconName::Database,
                        t("Try the demo"),
                        t("A sample shop database in SQLite, created on this computer. Nothing to install or set up."),
                        cx.listener(|this, _, window, cx| {
                            this.finish(cx);
                            window.dispatch_action(Box::new(OpenDemo), cx);
                        }),
                        cx,
                    ))
                    .child(start_card(
                        "welcome-import",
                        IconName::Download,
                        if self.importing {
                            t("Importing from CryoDB…")
                        } else {
                            t("Import from CryoDB")
                        },
                        self.imported.clone().unwrap_or_else(|| {
                            if cryodb {
                                t("Bring your CryoDB connections, saved queries and history. Nothing in CryoDB changes.").into()
                            } else {
                                t("Pick the folder where CryoDB kept its settings. Nothing in CryoDB changes.").into()
                            }
                        }),
                        cx.listener(move |this, _, _, cx| {
                            if cryodb {
                                this.import(None, cx);
                            } else {
                                this.pick_folder(cx);
                            }
                        }),
                        cx,
                    ))
                    .when(cryodb, |this| {
                        this.child(
                            h_flex().justify_end().child(
                                Button::new("welcome-import-folder", t("Import from another folder…"))
                                    .size(ButtonSize::Compact)
                                    .icon(IconName::FolderOpen)
                                    .disabled(self.importing)
                                    .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))),
                            ),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

fn start_card(
    id: &'static str,
    icon: IconName,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let colors = cx.theme().colors;
    h_flex()
        .id(id)
        .w_full()
        .p_3()
        .gap_3()
        .rounded_lg()
        .border_1()
        .border_color(colors.border)
        .cursor_pointer()
        .hover(|this| {
            this.bg(colors.element_hover)
                .border_color(colors.border_focused)
        })
        .on_click(on_click)
        .child(
            div()
                .p_2()
                .rounded_md()
                .bg(colors.accent_muted)
                .child(Icon::new(icon).color(Color::Accent)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(Label::new(title.into()).medium())
                .child(
                    div()
                        .text_size(LabelSize::Small.px())
                        .line_height(rems_from_px(16.))
                        .text_color(colors.text_muted)
                        .child(detail.into()),
                ),
        )
}

impl Render for Welcome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let body = self.body(cx);
        let step = self.step;
        let dots = [Step::Welcome, Step::Appearance, Step::Start].map(|candidate| {
            div().size(px(6.)).rounded_full().bg(if candidate == step {
                colors.accent
            } else {
                colors.border
            })
        });
        v_flex()
            .id("welcome")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => this.finish(cx),
                    "enter" | "right" => match this.step {
                        Step::Welcome => this.step = Step::Appearance,
                        Step::Appearance => this.step = Step::Start,
                        Step::Start => this.finish(cx),
                    },
                    "left" | "backspace" => {
                        this.step = match this.step {
                            Step::Start => Step::Appearance,
                            _ => Step::Welcome,
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .w(px(WIDTH))
            .max_w_full()
            .rounded_xl()
            .border_1()
            .border_color(colors.border)
            .bg(colors.elevated)
            .shadow_lg()
            .overflow_hidden()
            .child(div().w_full().px_6().pt_6().pb_4().child(body))
            .child(
                h_flex()
                    .px_6()
                    .py_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(h_flex().gap_1p5().children(dots))
                    .child(div().flex_1())
                    .child(
                        Button::new("welcome-skip", t("Skip"))
                            .style(ButtonStyle::Ghost)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                    )
                    .when(step != Step::Welcome, |this| {
                        this.child(
                            Button::new("welcome-back", t("Back"))
                                .style(ButtonStyle::Ghost)
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.step = match this.step {
                                        Step::Start => Step::Appearance,
                                        _ => Step::Welcome,
                                    };
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new(
                            "welcome-next",
                            if step == Step::Start {
                                t("Done")
                            } else {
                                t("Continue")
                            },
                        )
                        .style(ButtonStyle::Filled)
                        .size(ButtonSize::Compact)
                        .on_click(cx.listener(|this, _, _, cx| {
                            match this.step {
                                Step::Welcome => this.step = Step::Appearance,
                                Step::Appearance => this.step = Step::Start,
                                Step::Start => return this.finish(cx),
                            }
                            cx.notify();
                        })),
                    ),
            )
    }
}

pub struct WhatsNew {
    release: Release,
    focus_handle: FocusHandle,
}

impl EventEmitter<DismissEvent> for WhatsNew {}

impl Focusable for WhatsNew {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl WhatsNew {
    pub fn new(release: Release, cx: &mut Context<Self>) -> Self {
        Self {
            release,
            focus_handle: cx.focus_handle(),
        }
    }
}

impl Render for WhatsNew {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let sections = self.release.sections.iter().map(|(title, items)| {
            v_flex()
                .gap_1p5()
                .child(
                    Label::new(title.clone())
                        .size(LabelSize::Small)
                        .medium()
                        .color(Color::Accent),
                )
                .children(items.iter().map(|item| {
                    h_flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .flex_none()
                                .h(rems_from_px(20.))
                                .flex()
                                .items_center()
                                .child(div().size(px(4.)).rounded_full().bg(colors.text_muted)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .line_height(rems_from_px(20.))
                                .text_color(colors.text)
                                .child(item.clone()),
                        )
                }))
        });
        v_flex()
            .id("whats-new")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .w(px(WIDTH))
            .max_w_full()
            .max_h(rems_from_px(640.))
            .rounded_xl()
            .border_1()
            .border_color(colors.border)
            .bg(colors.elevated)
            .shadow_lg()
            .overflow_hidden()
            .child(
                h_flex()
                    .px_6()
                    .pt_5()
                    .pb_3()
                    .gap_3()
                    .child(img("images/logo.png").size(rems_from_px(36.)))
                    .child(
                        v_flex()
                            .child(
                                Label::new(ui::tf(
                                    "What's new in Cryo {}",
                                    &[&self.release.version],
                                ))
                                .size(LabelSize::Large)
                                .medium(),
                            )
                            .child(
                                Label::new(self.release.date.clone())
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .id("whats-new-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_6()
                    .pb_4()
                    .gap_4()
                    .children(sections),
            )
            .child(
                h_flex()
                    .px_6()
                    .py_3()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(div().flex_1())
                    .child(
                        Button::new("whats-new-ok", t("Got it"))
                            .style(ButtonStyle::Filled)
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(DismissEvent))),
                    ),
            )
    }
}
