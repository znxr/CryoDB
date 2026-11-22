use std::sync::Arc;

use actions::workspace::OpenAiSettings;
use gpui::{Action, img};
use session::Session;
use settings::{AiStore, Settings};
use ui::{EmptyState, prelude::*};

use crate::{context::catalog_tables, ops::copy, panel::AssistantPanel};

const SUGGESTION_COUNT: usize = 4;
const SUGGESTIONS_WIDTH: Pixels = px(640.);

fn open_settings_button(id: &'static str, label: &'static str) -> Button {
    Button::new(id, label)
        .icon(IconName::Settings)
        .style(ButtonStyle::Filled)
        .size(ButtonSize::Compact)
        .on_click(|_, window, cx| window.dispatch_action(OpenAiSettings.boxed_clone(), cx))
}

impl AssistantPanel {
    pub(crate) fn render_disabled(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(cx.theme().colors.surface)
            .font_ui(cx)
            .child(
                EmptyState::new(
                    IconName::Sparkles,
                    t("Cryo AI is off"),
                    t("Turn it on to chat about your schema, data and SQL."),
                )
                .action(
                    Button::new("assistant-enable", t("Turn on Cryo AI"))
                        .icon(IconName::Power)
                        .style(ButtonStyle::Filled)
                        .size(ButtonSize::Compact)
                        .on_click(|_, _, cx| {
                            Settings::update(cx, |settings| settings.assistant.enabled = true)
                        }),
                ),
            )
    }

    fn suggestions(&self, cx: &App) -> Vec<String> {
        let session = Session::global(cx).read(cx);
        let connection = self.sql_connection().and_then(|id| session.connection(id));
        let mut out = Vec::new();
        if self.snapshot.tab.is_some() && !self.context.hide_tab {
            out.push(String::from(t(
                "Explain the SQL in my editor and how to make it faster",
            )));
        }
        match connection {
            Some(connection) => {
                let largest = catalog_tables(connection)
                    .into_iter()
                    .filter(|table| table.object.kind == domain::ObjectKind::Table)
                    .max_by_key(|table| {
                        table
                            .object
                            .detail
                            .as_deref()
                            .and_then(crate::context::parse_compact_count)
                            .unwrap_or(0)
                    })
                    .map(|table| table.object.name.to_string());
                out.push(ui::tf(
                    "Summarize the {} schema and how its tables relate",
                    &[&connection.name],
                ));
                if let Some(table) = largest {
                    out.push(ui::tf("Describe {} and show a few sample rows", &[&table]));
                }
                out.push(String::from(t(
                    "Which tables are the largest, and are any missing a primary key?",
                )));
                out.push(String::from(t(
                    "Find columns that look like foreign keys but have no index",
                )));
            }
            None => out.extend(
                [
                    t("Write a query that finds duplicate emails in a users table"),
                    t("When should I use EXISTS instead of a JOIN?"),
                    t("How do I index a JSON column in PostgreSQL?"),
                    t("Explain window functions with an example"),
                ]
                .map(String::from),
            ),
        }
        out.truncate(SUGGESTION_COUNT);
        out
    }

    fn render_setup(&self, cx: &App) -> Div {
        let colors = cx.theme().colors;
        let message = AiStore::global(cx)
            .and_then(|store| store.read(cx).chat_config(0.0).err())
            .unwrap_or_else(|| SharedString::from(t("Choose a provider and model in Settings.")));
        v_flex()
            .w_full()
            .max_w(SUGGESTIONS_WIDTH)
            .gap_3()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(colors.border_variant)
            .bg(colors.element)
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::Plug).size(IconSize::Small).color(Color::Accent))
                    .child(Label::new(t("Connect a model")).size(LabelSize::Small).semibold()),
            )
            .child(
                div()
                    .text_size(rems_from_px(13.))
                    .line_height(rems_from_px(19.))
                    .text_color(colors.text_muted)
                    .child(message),
            )
            .child(
                div()
                    .text_size(rems_from_px(12.))
                    .line_height(rems_from_px(18.))
                    .text_color(colors.text_placeholder)
                    .child(t("Cryo AI works with Anthropic, OpenAI, OpenRouter, Groq, local Ollama or LM Studio, and any OpenAI-compatible endpoint. Keys stay in the system keyring.")),
            )
            .child(h_flex().child(open_settings_button("assistant-setup", t("Open AI settings"))))
    }

    pub(crate) fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let zoomed = self.snapshot.zoomed;
        let ready = self.is_ready(cx);
        let greeting = match (ready, self.connection_name(cx)) {
            (false, _) => SharedString::from(t("Connect a model to start chatting.")),
            (true, Some(name)) => SharedString::from(ui::tf(
                "Ask about schema, data, performance or SQL on {}.",
                &[&name],
            )),
            (true, None) => {
                SharedString::from(t("Connect to a database to ask about its schema and data."))
            }
        };
        let setup = (!ready).then(|| self.render_setup(cx));
        let suggestions = if ready {
            self.suggestions(cx)
        } else {
            Vec::new()
        };

        let cards = suggestions
            .into_iter()
            .enumerate()
            .map(|(ix, suggestion)| {
                let weak = weak.clone();
                let text: Arc<str> = Arc::from(suggestion.as_str());
                let menu_text = text.clone();
                let menu_weak = weak.clone();
                h_flex()
                    .id(("assistant-suggestion", ix))
                    .min_w_0()
                    .items_start()
                    .map(|this| {
                        if zoomed {
                            this.flex_none().w((SUGGESTIONS_WIDTH - px(8.)) / 2.)
                        } else {
                            this.w_full()
                        }
                    })
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.element)
                    .cursor_pointer()
                    .hover(|style| style.bg(colors.element_hover).border_color(colors.border))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(rems_from_px(13.))
                            .text_color(colors.text)
                            .child(SharedString::from(suggestion)),
                    )
                    .child(
                        div().flex_none().pt_0p5().child(
                            Icon::new(IconName::ArrowRight)
                                .size(IconSize::XSmall)
                                .color(Color::Placeholder),
                        ),
                    )
                    .on_click(move |_, _, cx| {
                        let text = text.clone();
                        weak.update(cx, |this, cx| this.submit(text, cx)).ok();
                    })
                    .context_menu(move |menu, _, _| {
                        let send = menu_text.clone();
                        let edit = menu_text.clone();
                        let copy_text = menu_text.clone();
                        let send_weak = menu_weak.clone();
                        let edit_weak = menu_weak.clone();
                        menu.entry(t("Send"), Some(IconName::Send), move |_, cx| {
                            let text = send.clone();
                            send_weak.update(cx, |this, cx| this.submit(text, cx)).ok();
                        })
                        .entry(
                            t("Edit before sending"),
                            Some(IconName::Pencil),
                            move |window, cx| {
                                let text = edit.to_string();
                                edit_weak
                                    .update(cx, |this, cx| {
                                        this.composer
                                            .update(cx, |input, cx| input.set_text(text, cx));
                                        this.focus_composer(window, cx);
                                        cx.notify();
                                    })
                                    .ok();
                            },
                        )
                        .entry(
                            t("Copy prompt"),
                            Some(IconName::Copy),
                            move |_, cx| copy(copy_text.to_string(), cx),
                        )
                    })
            })
            .collect::<Vec<_>>();

        let columns = if zoomed { 2 } else { 1 };
        let mut cards = cards.into_iter();
        let mut rows = Vec::new();
        loop {
            let row: Vec<_> = cards.by_ref().take(columns).collect();
            if row.is_empty() {
                break;
            }
            rows.push(div().flex().flex_row().w_full().gap_2().children(row));
        }

        div()
            .id("assistant-empty")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .px_4()
                    .pt_8()
                    .pb(self.composer_height.get() + px(16.))
                    .gap_4()
                    .child(img("images/logo.png").size(rems_from_px(if zoomed {
                        72.
                    } else {
                        60.
                    })))
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(
                                Label::new(t("How can Cryo AI help?"))
                                    .size(if zoomed {
                                        LabelSize::Title
                                    } else {
                                        LabelSize::Large
                                    })
                                    .semibold(),
                            )
                            .child(
                                div()
                                    .text_center()
                                    .text_size(rems_from_px(13.))
                                    .text_color(colors.text_muted)
                                    .child(greeting),
                            ),
                    )
                    .children(setup)
                    .child(
                        v_flex()
                            .flex_none()
                            .w_full()
                            .when(zoomed, |this| this.max_w(SUGGESTIONS_WIDTH))
                            .gap_2()
                            .children(rows),
                    ),
            )
    }
}
