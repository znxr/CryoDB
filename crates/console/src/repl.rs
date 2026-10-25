use std::{sync::Arc, time::Instant};

use domain::{ConnectionStatus, ConsoleLevel, ExecutionStatus};
use gpui::Timer;
use session::{HistoryRecord, HistoryStore, SIMULATED_LATENCY, Session};
use ui::prelude::*;

use crate::item::ConsoleItem;

fn unreachable_error(source: &str, status: ConnectionStatus) -> Option<Arc<str>> {
    let reason = match status {
        ConnectionStatus::Failed => "connection failed",
        ConnectionStatus::Disconnected => "not connected",
        ConnectionStatus::Connected | ConnectionStatus::Connecting => return None,
    };
    Some(Arc::from(format!("could not reach {source}: {reason}")))
}

impl ConsoleItem {
    pub(crate) fn submit(&mut self, cx: &mut Context<Self>) {
        if self.running.is_some() {
            return;
        }
        let text = self.prompt.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let session = Session::global(cx).read(cx);
        let Some(connection) = self
            .repl_connection
            .and_then(|id| session.connection(id))
            .or_else(|| session.connections().first())
        else {
            return;
        };
        let connection_id = connection.id;
        let source = connection.name.clone();
        let error = unreachable_error(&source, connection.status);
        self.prompt.update(cx, |input, cx| input.clear(cx));
        self.set_paused(false, cx);
        let statement: Arc<str> = Arc::from(text);
        let store = self.store.clone();
        let started = Instant::now();
        self.running = Some(cx.spawn(async move |this, cx| {
            Timer::after(SIMULATED_LATENCY).await;
            let duration_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
            this.update(cx, |this, cx| {
                this.running = None;
                store.update(cx, |store, cx| match &error {
                    Some(error) => store.push(ConsoleLevel::Error, source, error.clone(), None, cx),
                    None => store.push(
                        ConsoleLevel::Query,
                        source,
                        statement.clone(),
                        Some(duration_ms),
                        cx,
                    ),
                });
                HistoryStore::global(cx).update(cx, |history, cx| {
                    history.record(
                        HistoryRecord {
                            connection: connection_id,
                            statement,
                            duration_ms,
                            rows: None,
                            status: if error.is_some() {
                                ExecutionStatus::Failed
                            } else {
                                ExecutionStatus::Success
                            },
                            error,
                        },
                        cx,
                    );
                });
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    pub(crate) fn render_repl(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let weak = cx.entity().downgrade();
        let session = Session::global(cx);
        let session = session.read(cx);
        let current = self
            .repl_connection
            .and_then(|id| session.connection(id))
            .or_else(|| session.connections().first());
        let label = current
            .map(|connection| SharedString::from(connection.name.to_string()))
            .unwrap_or_else(|| SharedString::from("No connection"));
        let current_id = current.map(|connection| connection.id);
        let options = session.connections().iter().map(|connection| {
            let weak = weak.clone();
            let id = connection.id;
            SelectOption::new(SharedString::from(connection.name.to_string()))
                .icon(IconName::Database)
                .detail(SharedString::from(connection.status.label()))
                .selected(current_id == Some(id))
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.repl_connection = Some(id);
                        cx.emit(workspace::ItemEvent::UpdateTab);
                        cx.notify();
                    })
                    .ok();
                })
        });
        let select = Select::new("console-repl-connection", label)
            .icon(IconName::Database)
            .size(ButtonSize::Compact)
            .options(options);

        h_flex()
            .w_full()
            .flex_none()
            .h(px(38.))
            .px_3()
            .gap_2()
            .border_t_1()
            .border_color(colors.border)
            .bg(colors.surface)
            .child(select)
            .child(
                Icon::new(IconName::ChevronRight)
                    .size(IconSize::Small)
                    .color(Color::Accent),
            )
            .child(div().flex_1().min_w_0().child(self.prompt.clone()))
            .child(if self.running.is_some() {
                div()
                    .flex()
                    .flex_none()
                    .size(ButtonSize::Compact.height())
                    .items_center()
                    .justify_center()
                    .child(Spinner::new().size(IconSize::XSmall).id("console-running"))
                    .into_any_element()
            } else {
                IconButton::new("console-run", IconName::Play)
                    .size(ButtonSize::Compact)
                    .tooltip_with_key("Run statement", "Enter")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx)))
                    .into_any_element()
            })
    }
}
