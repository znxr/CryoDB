use std::{sync::Arc, time::Duration};

use domain::{ConsoleLevel, ExecutionStatus};
use session::{HistoryRecord, HistoryStore, Session};
use ui::{Kbd, prelude::*};

use crate::item::ConsoleItem;

impl ConsoleItem {
    pub(crate) fn submit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.prompt.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.prompt.update(cx, |input, cx| input.clear(cx));
        let session = Session::global(cx);
        let connection = self
            .repl_connection
            .and_then(|id| session.read(cx).connection(id))
            .or_else(|| session.read(cx).connections().first())
            .map(|connection| (connection.id, connection.name.clone()));
        let (connection_id, source): (Option<_>, Arc<str>) = match connection {
            Some((id, name)) => (Some(id), name),
            None => (None, Arc::from("Cryo")),
        };
        let statement: Arc<str> = Arc::from(text.as_str());
        let failed = text.to_lowercase().contains("drop");
        if !self.auto_scroll {
            self.auto_scroll = true;
        }
        self.store.update(cx, |store, cx| {
            store.push(
                ConsoleLevel::Query,
                source.clone(),
                statement.clone(),
                None,
                cx,
            )
        });
        let store = self.store.clone();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            store
                .update(cx, |store, cx| {
                    if failed {
                        store.push(
                            ConsoleLevel::Error,
                            source.clone(),
                            "ERROR: permission denied: DROP statements are blocked in the console",
                            Some(1),
                            cx,
                        )
                    } else {
                        store.push(
                            ConsoleLevel::Info,
                            source.clone(),
                            "1 row in 0.4 ms",
                            Some(0),
                            cx,
                        )
                    }
                })
                .ok();
            let Some(connection) = connection_id else {
                return;
            };
            cx.update(|cx| {
                let history = HistoryStore::global(cx);
                history.update(cx, |history, cx| {
                    history.record(
                        HistoryRecord {
                            connection,
                            statement,
                            duration_ms: if failed { 1 } else { 0 },
                            rows: (!failed).then_some(1),
                            status: if failed {
                                ExecutionStatus::Failed
                            } else {
                                ExecutionStatus::Success
                            },
                            error: failed.then(|| {
                                Arc::from("permission denied: DROP statements are blocked")
                            }),
                        },
                        cx,
                    );
                });
            })
            .ok();
        })
        .detach();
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
            .child(Kbd::new("Enter"))
            .child(
                IconButton::new("console-run", IconName::CornerDownLeft)
                    .size(ButtonSize::Compact)
                    .tooltip("Run statement")
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx)),
                    ),
            )
    }
}
