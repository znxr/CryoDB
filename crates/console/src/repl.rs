use std::sync::Arc;

use domain::{ConsoleLevel, ResultSet, Value};
use session::{
    Session, SessionError,
    db::{CancelToken, ExecuteOptions, StatementOutcome},
};
use ui::prelude::*;

use crate::item::ConsoleItem;

const PREVIEW_ROWS: usize = 20;

fn cell_text(value: Value) -> String {
    match value {
        Value::Null => String::from("NULL"),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::Text(text) => text.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

fn preview(outcomes: &[StatementOutcome]) -> Vec<String> {
    let Some(rows) = outcomes.iter().rev().find_map(StatementOutcome::rows) else {
        return Vec::new();
    };
    let result: &dyn ResultSet = rows.as_ref();
    let columns = result.columns();
    if columns.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![
        columns
            .iter()
            .map(|column| column.name.as_ref())
            .collect::<Vec<_>>()
            .join(" | "),
    ];
    let shown = result.row_count().min(PREVIEW_ROWS);
    lines.extend((0..shown).map(|row| {
        (0..columns.len())
            .map(|column| cell_text(result.value(row, column)))
            .collect::<Vec<_>>()
            .join(" | ")
    }));
    let hidden = result.row_count() - shown;
    if hidden > 0 {
        lines.push(if hidden == 1 {
            ui::t("… 1 more row (open the query in an editor tab to see all)").to_string()
        } else {
            ui::tf(
                "… {} more rows (open the query in an editor tab to see all)",
                &[&hidden],
            )
        });
    }
    lines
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
        let session = Session::global(cx);
        let active = session.read(cx).active_id();
        let Some(connection) = self
            .repl_connection
            .or(active)
            .and_then(|id| session.read(cx).connection(id))
        else {
            self.store.update(cx, |store, cx| {
                store.push(
                    ConsoleLevel::Warning,
                    Arc::from("Cryo"),
                    t("Choose a connection for the console first.").to_string(),
                    None,
                    cx,
                )
            });
            return;
        };
        let id = connection.id;
        let source: Arc<str> = connection.name.clone();
        if let Some(reason) = query_editor::confirmation_reason(connection, &text)
            && self.repl_confirm.as_ref() != Some(&(id, text.clone()))
        {
            self.repl_confirm = Some((id, text));
            self.store.update(cx, |store, cx| {
                store.push(
                    ConsoleLevel::Warning,
                    source,
                    ui::tf("{} — press Enter again to run it.", &[&reason]),
                    None,
                    cx,
                )
            });
            cx.notify();
            return;
        }
        self.repl_confirm = None;
        self.prompt.update(cx, |input, cx| input.clear(cx));
        self.set_paused(false, cx);
        let execute = session.update(cx, |session, cx| {
            session.execute(id, text, ExecuteOptions::default(), CancelToken::new(), cx)
        });
        let store = self.store.clone();
        self.running = Some(cx.spawn(async move |this, cx| {
            let result = execute.await;
            this.update(cx, |this, cx| {
                this.running = None;
                store.update(cx, |store, cx| match result {
                    Ok(outcomes) => {
                        for line in preview(&outcomes) {
                            store.push(ConsoleLevel::Info, source.clone(), line, None, cx);
                        }
                    }
                    Err(
                        error @ (SessionError::NotConnected(_)
                        | SessionError::UnknownConnection(_)
                        | SessionError::Unsupported(_)
                        | SessionError::Storage(_)),
                    ) => store.push(ConsoleLevel::Error, source, error.to_string(), None, cx),
                    Err(_) => {}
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
            .unwrap_or_else(|| SharedString::from(t("No connection")));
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
                        this.repl_confirm = None;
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
            .h(rems_from_px(38.))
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
                    .tooltip_with_key(t("Run statement"), "Enter")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx)))
                    .into_any_element()
            })
    }
}
