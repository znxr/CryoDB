use actions::workspace::OpenRelated;
use domain::ConnectionId;
use gpui::{DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Task, point};
use session::{Session, vectors::search_script};
use ui::{TextInput, TextInputEvent, prelude::*};

pub(crate) struct DatabaseSearch {
    connection: ConnectionId,
    input: Entity<TextInput>,
    busy: Option<SharedString>,
    error: Option<SharedString>,
    task: Option<Task<()>>,
    _subscription: gpui::Subscription,
}

impl EventEmitter<DismissEvent> for DatabaseSearch {}

impl Focusable for DatabaseSearch {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

pub(crate) fn open(connection: ConnectionId, window: &mut Window, cx: &mut App) {
    let search = cx.new(|cx| {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .compact()
                .placeholder(t("Describe what you are looking for"))
        });
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this: &mut DatabaseSearch, _, event: &TextInputEvent, window, cx| {
                if *event == TextInputEvent::Submitted {
                    this.submit(window, cx);
                }
            },
        );
        DatabaseSearch {
            connection,
            input,
            busy: None,
            error: None,
            task: None,
            _subscription: subscription,
        }
    });
    let viewport = window.viewport_size();
    let position = point(viewport.width / 2. - px(230.), px(90.));
    ui::show_overlay(search.clone(), position, Corner::TopLeft, window, cx);
    let input = search.read(cx).input.clone();
    input.read(cx).focus(window);
}

impl DatabaseSearch {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() || self.busy.is_some() {
            return;
        }
        let Some(store) = settings::AiStore::global(cx) else {
            self.error = Some(t("Cryo AI is not set up").into());
            cx.notify();
            return;
        };
        let config = store.update(cx, |store, _| store.embedding_config());
        let connection = self.connection;
        let session = Session::global(cx);
        let Some(driver) = session
            .read(cx)
            .connection(connection)
            .map(|found| found.driver)
        else {
            return;
        };
        let columns = session.update(cx, |session, cx| session.vector_columns(connection, cx));
        let question = text.clone();
        let embedding = runtime::spawn_result(async move { ai::embed(&config, &text).await });
        self.busy = Some(t("Embedding the text and finding vector columns…").into());
        self.error = None;
        cx.notify();
        self.task = Some(cx.spawn_in(window, async move |this, cx| {
            let columns = columns.await;
            let values = match embedding.await {
                Ok(result) => result.map_err(|error| error.to_string()),
                Err(_) => Err(String::from(t("Cancelled"))),
            };
            this.update_in(cx, |this, window, cx| {
                this.busy = None;
                let columns = match columns {
                    Ok(columns) if columns.is_empty() => {
                        this.error = Some(t("This database has no vector columns.").into());
                        cx.notify();
                        return;
                    }
                    Ok(columns) => columns,
                    Err(error) => {
                        this.error = Some(error.to_string().into());
                        cx.notify();
                        return;
                    }
                };
                let values = match values {
                    Ok(values) => values,
                    Err(error) => {
                        this.error = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                let Some(sql) = search_script(driver, &columns, &values, &question) else {
                    this.error = Some(
                        tf(
                            "No vector column has {} dimensions. Pick a matching embedding model in Settings › Cryo AI.",
                            &[&values.len()],
                        )
                        .into(),
                    );
                    cx.notify();
                    return;
                };
                window.dispatch_action(
                    Box::new(OpenRelated {
                        connection,
                        title: SharedString::from("semantic-search.sql"),
                        sql: sql.into(),
                    }),
                    cx,
                );
                cx.emit(DismissEvent);
            })
            .ok();
        }));
    }
}

impl Render for DatabaseSearch {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = settings::AiStore::global(cx)
            .map(|store| {
                let store = store.read(cx);
                format!(
                    "{} · {}",
                    store.embedding_provider().label(),
                    store.embedding_model()
                )
            })
            .unwrap_or_default();
        let status = match (&self.error, &self.busy) {
            (Some(error), _) => (error.clone(), Color::Danger),
            (None, Some(busy)) => (busy.clone(), Color::Muted),
            (None, None) => (
                SharedString::from(tf("Enter searches every vector column · {}", &[&model])),
                Color::Muted,
            ),
        };
        div()
            .id("database-semantic-search")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.busy.is_none() {
                    cx.emit(DismissEvent)
                }
            }))
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(DismissEvent);
                }
            }))
            .child(
                Popover::new()
                    .title(t("Semantic search in the whole database"))
                    .width(px(460.))
                    .child(
                        v_flex().gap_2().child(self.input.clone()).child(
                            h_flex()
                                .gap_2()
                                .when(self.busy.is_some(), |this| {
                                    this.child(
                                        ui::Spinner::new()
                                            .id("database-search-spinner")
                                            .size(IconSize::XSmall),
                                    )
                                })
                                .child(
                                    Label::new(status.0).size(LabelSize::XSmall).color(status.1),
                                ),
                        ),
                    ),
            )
    }
}
