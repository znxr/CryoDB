use gpui::{
    DismissEvent, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Subscription, Task,
    WeakEntity, point,
};
use session::{
    Session,
    db::{CancelToken, ExecuteOptions},
    schema_sql::{AlterColumn, ColumnShape, alter_column_sql},
};
use ui::{Switch, prelude::*};

use crate::item::TableStructureItem;

const WIDTH: Pixels = px(440.);

pub(crate) struct AlterColumnEditor {
    item: WeakEntity<TableStructureItem>,
    column: SharedString,
    before: ColumnShape,
    nullable: bool,
    type_input: Entity<TextInput>,
    default_input: Entity<TextInput>,
    error: Option<SharedString>,
    armed: Option<String>,
    running: bool,
    task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<DismissEvent> for AlterColumnEditor {}

impl Focusable for AlterColumnEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.type_input.focus_handle(cx)
    }
}

impl AlterColumnEditor {
    fn new(
        item: WeakEntity<TableStructureItem>,
        column: SharedString,
        before: ColumnShape,
        nullable: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let type_input = cx.new(|cx| {
            TextInput::new(cx)
                .mono()
                .compact()
                .placeholder(t("Type"))
                .with_text(before.data_type.clone())
        });
        let default_input = cx.new(|cx| {
            TextInput::new(cx)
                .mono()
                .compact()
                .placeholder(t("No default"))
                .with_text(before.default.clone().unwrap_or_default())
        });
        let subscriptions = [&type_input, &default_input]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |this, _, event: &TextInputEvent, cx| match event {
                    TextInputEvent::Submitted => this.apply(cx),
                    TextInputEvent::Changed => {
                        this.error = None;
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            item,
            column,
            before,
            nullable,
            type_input,
            default_input,
            error: None,
            armed: None,
            running: false,
            task: None,
            _subscriptions: subscriptions,
        }
    }

    fn after(&self, cx: &App) -> ColumnShape {
        let default = self.default_input.read(cx).text().trim().to_string();
        ColumnShape {
            data_type: self.type_input.read(cx).text().trim().to_string(),
            nullable: self.nullable,
            default: (!default.is_empty()).then_some(default),
        }
    }

    fn statements(&self, cx: &App) -> Result<Vec<String>, String> {
        let Some(item) = self.item.upgrade() else {
            return Err(t("The table is closed").into());
        };
        let item = item.read(cx);
        let Some(driver) = item.driver(cx) else {
            return Err(t("The connection is gone").into());
        };
        alter_column_sql(&AlterColumn {
            driver,
            schema: &item.structure.schema,
            table: &item.structure.name,
            column: &self.column,
            before: self.before.clone(),
            after: self.after(cx),
            ddl: &item.structure.ddl,
        })
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let statements = match self.statements(cx) {
            Ok(statements) if statements.is_empty() => {
                cx.emit(DismissEvent);
                return;
            }
            Ok(statements) => statements,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        let Some(item) = self.item.upgrade() else {
            return;
        };
        let connection = item.read(cx).connection;
        let script = statements.join("\n");
        let production = Session::global(cx)
            .read(cx)
            .connection(connection)
            .is_some_and(|found| found.environment == domain::Environment::Production);
        if production && self.armed.as_deref() != Some(script.as_str()) {
            self.armed = Some(script);
            self.error = Some(t("Production · press Apply again to run these statements.").into());
            cx.notify();
            return;
        }
        self.armed = None;
        self.running = true;
        self.error = None;
        cx.notify();
        let run = Session::global(cx).update(cx, |session, cx| {
            session.execute(
                connection,
                statements.join("\n"),
                ExecuteOptions::default(),
                CancelToken::new(),
                cx,
            )
        });
        self.task = Some(cx.spawn(async move |this, cx| {
            let failure = match run.await {
                Ok(outcomes) => outcomes
                    .iter()
                    .find_map(|outcome| outcome.error().map(ToString::to_string)),
                Err(error) => Some(error.to_string()),
            };
            this.update(cx, |this, cx| {
                this.running = false;
                match failure {
                    Some(message) => {
                        this.error = Some(message.into());
                        cx.notify();
                    }
                    None => {
                        this.item.update(cx, |item, cx| item.refresh(cx)).ok();
                        cx.emit(DismissEvent);
                    }
                }
            })
            .ok();
        }));
    }

    fn field(label: &'static str, input: Entity<TextInput>) -> impl IntoElement {
        v_flex()
            .gap_1()
            .child(
                Label::new(label)
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            )
            .child(input)
    }
}

impl Render for AlterColumnEditor {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let preview = self.statements(cx);
        let (sql, problem) = match &preview {
            Ok(statements) if statements.is_empty() => (Vec::new(), None),
            Ok(statements) => (statements.clone(), None),
            Err(error) => (Vec::new(), Some(SharedString::from(error.clone()))),
        };
        let error = self.error.clone().or(problem);
        let can_apply = !sql.is_empty() && !self.running && preview.is_ok();
        let nullable = self.nullable;

        div()
            .id("alter-column")
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if !this.running {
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
                    .title(tf("Alter column · {}", &[&self.column]))
                    .width(WIDTH)
                    .child(
                        v_flex()
                            .gap_3()
                            .child(Self::field(t("Type"), self.type_input.clone()))
                            .child(Self::field(
                                t("Default expression"),
                                self.default_input.clone(),
                            ))
                            .child(
                                Switch::new("alter-nullable", nullable)
                                    .label(t("Allow NULL"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.nullable = !this.nullable;
                                        this.error = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                v_flex()
                                    .w_full()
                                    .p_2()
                                    .gap_0p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(colors.border_variant)
                                    .bg(colors.editor)
                                    .map(|this| {
                                        if sql.is_empty() {
                                            this.child(
                                                Label::new(t("No changes yet"))
                                                    .size(LabelSize::Small)
                                                    .color(Color::Placeholder),
                                            )
                                        } else {
                                            this.children(sql.iter().map(|line| {
                                                div()
                                                    .w_full()
                                                    .text_size(rems_from_px(12.))
                                                    .font_mono(cx)
                                                    .text_color(colors.text)
                                                    .child(line.clone())
                                            }))
                                        }
                                    }),
                            )
                            .when_some(error, |this, error| {
                                this.child(
                                    Label::new(error)
                                        .size(LabelSize::Small)
                                        .color(Color::Danger),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap_2()
                                    .justify_end()
                                    .child(
                                        Button::new("alter-cancel", t("Cancel"))
                                            .size(ButtonSize::Compact)
                                            .style(ButtonStyle::Ghost)
                                            .on_click(
                                                cx.listener(|_, _, _, cx| cx.emit(DismissEvent)),
                                            ),
                                    )
                                    .child(
                                        Button::new(
                                            "alter-apply",
                                            if self.running {
                                                t("Applying…")
                                            } else {
                                                t("Apply")
                                            },
                                        )
                                        .size(ButtonSize::Compact)
                                        .style(ButtonStyle::Filled)
                                        .disabled(!can_apply)
                                        .on_click(cx.listener(|this, _, _, cx| this.apply(cx))),
                                    ),
                            ),
                    ),
            )
    }
}

impl TableStructureItem {
    pub(crate) fn alter_column(
        &mut self,
        ix: usize,
        toggle_nullable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(column) = self.structure.columns.get(ix) else {
            return;
        };
        let before = ColumnShape {
            data_type: column.data_type.to_string(),
            nullable: column.nullable,
            default: column.default.as_deref().map(str::to_string),
        };
        let nullable = before.nullable != toggle_nullable;
        let name = SharedString::from(column.name.to_string());
        let item = cx.entity().downgrade();
        let editor = cx.new(|cx| AlterColumnEditor::new(item, name, before, nullable, cx));
        let position = window.mouse_position() + point(px(-24.), px(12.));
        ui::show_overlay(editor.clone(), position, Corner::TopLeft, window, cx);
        editor.read(cx).type_input.read(cx).focus(window);
    }
}
