use domain::{ConnectionField, DriverKind};
use ui::{Checkbox, prelude::*};

use crate::{
    connect_screen::ConnectScreen,
    drivers,
    form::{checks, control, fixed, hint, row},
    model::{Field, Method},
};

impl ConnectScreen {
    pub(crate) fn connection_summary(&self, cx: &App) -> SharedString {
        if self.is_file() {
            return SharedString::new_static(if self.form.open_read_only {
                "File · read-only"
            } else {
                "File"
            });
        }
        let mut parts = vec![self.form.method.label().to_string()];
        parts.extend(
            self.extra_database_fields()
                .into_iter()
                .map(|field| self.text(field, cx))
                .filter(|value| !value.is_empty()),
        );
        parts.join(" · ").into()
    }

    pub(crate) fn set_method(
        &mut self,
        method: Method,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.method = method;
        self.errors.retain(|(field, _)| {
            !matches!(
                field,
                Field::Host | Field::Port | Field::Socket | Field::Url
            )
        });
        if !self.advanced_open {
            let focus = match method {
                Method::HostPort => Field::Host,
                Method::Socket => Field::Socket,
                Method::Url => Field::Url,
            };
            self.focus_field(focus, window, cx);
        }
        cx.notify();
    }

    fn render_method(&self, cx: &mut Context<Self>) -> Option<Div> {
        let methods = drivers::methods(self.form.driver);
        if methods.len() < 2 {
            return None;
        }
        let selected = methods
            .iter()
            .position(|method| *method == self.form.method)
            .unwrap_or(0);
        let weak = cx.entity().downgrade();
        let control_element = methods
            .iter()
            .fold(
                SegmentedControl::new("connect-method"),
                |control, method| control.option(method.label(), Some(method.icon())),
            )
            .selected(selected)
            .on_select(move |ix, window, cx| {
                let Some(method) = methods.get(ix).copied() else {
                    return;
                };
                weak.update(cx, |this, cx| this.set_method(method, window, cx))
                    .ok();
            });
        Some(control(
            "Connect using",
            h_flex().child(control_element),
            cx,
        ))
    }

    pub(crate) fn database_label(&self) -> &'static str {
        match (self.form.driver, drivers::database_field(self.form.driver)) {
            (DriverKind::Oracle, _) if self.form.oracle_sid => "SID",
            (DriverKind::Oracle, _) => "Service name",
            (_, Some(field)) => field.label(),
            (_, None) => ConnectionField::Database.label(),
        }
    }

    fn render_oracle_target(&self, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let sid = self.form.oracle_sid;
        let options = [("Service name", false), ("SID", true)].map(|(label, value)| {
            let weak = weak.clone();
            SelectOption::new(label)
                .selected(sid == value)
                .on_select(move |_, cx| {
                    weak.update(cx, |this, cx| {
                        this.form.oracle_sid = value;
                        cx.notify();
                    })
                    .ok();
                })
        });
        fixed(
            px(200.),
            control(
                "Connect by",
                Select::new(
                    "connect-oracle-target",
                    if sid { "SID" } else { "Service name" },
                )
                .full_width()
                .options(options),
                cx,
            ),
        )
    }

    fn render_extra_fields(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.form.method == Method::Url {
            return None;
        }
        let element = match self.form.driver {
            DriverKind::Oracle => self.render_oracle_target(cx),
            DriverKind::Postgres | DriverKind::CockroachDb => {
                row().child(self.field("Schema", Field::Schema, cx))
            }
            DriverKind::MongoDb => row()
                .child(self.field("Auth database", Field::AuthDatabase, cx))
                .child(self.field("Replica set", Field::ReplicaSet, cx)),
            DriverKind::Cassandra => {
                row().child(self.field("Local datacenter", Field::Datacenter, cx))
            }
            _ => return None,
        };
        Some(element.into_any_element())
    }

    fn render_file_options(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_3()
            .child(
                checks()
                    .child(
                        Checkbox::new("connect-create-missing", self.form.create_if_missing)
                            .label("Create if missing")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.form.create_if_missing = !this.form.create_if_missing;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("connect-open-read-only", self.form.open_read_only)
                            .label("Open file read-only")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.form.open_read_only = !this.form.open_read_only;
                                cx.notify();
                            })),
                    ),
            )
            .child(hint(
                if self.form.driver == DriverKind::DuckDb {
                    "Leave the path empty and use :memory: for a throwaway in-memory database."
                } else {
                    "SQLite opens the file directly. Nothing leaves this machine."
                },
                cx,
            ))
            .into_any_element()
    }

    pub(crate) fn render_connection(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.is_file() {
            return self.render_file_options(cx);
        }
        let method = self.render_method(cx);
        let extras = self.render_extra_fields(cx);
        let empty = method.is_none() && extras.is_none();
        v_flex()
            .gap_4()
            .children(method)
            .children(extras)
            .when(empty, |this| {
                this.child(hint("This driver only connects with host and port.", cx))
            })
            .into_any_element()
    }
}
