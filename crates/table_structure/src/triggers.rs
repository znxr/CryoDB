use actions::workspace::OpenSql;
use domain::{NotificationLevel, TriggerDefinition};
use gpui::Action;
use ui::{ContextMenuItem, EmptyState, Switch, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, header_cell, header_row, notice, row_base},
};

const ENABLED: Pixels = px(54.);
const NAME: Pixels = px(220.);
const TIMING: Pixels = px(90.);
const EVENTS: Pixels = px(220.);

fn create_statement(trigger: &TriggerDefinition, table: &str) -> String {
    let events = trigger
        .events
        .iter()
        .map(|event| event.as_ref())
        .collect::<Vec<_>>()
        .join(" OR ");
    format!(
        "CREATE TRIGGER {}\n  {} {events} ON {table}\n  FOR EACH ROW EXECUTE FUNCTION {}();",
        trigger.name,
        trigger.timing.label(),
        trigger.function
    )
}

fn function_source(function: &str) -> String {
    format!(
        "CREATE OR REPLACE FUNCTION {function}()\nRETURNS trigger\nLANGUAGE plpgsql AS $$\nBEGIN\n  NEW.updated_at := now();\n  RETURN NEW;\nEND;\n$$;"
    )
}

impl TableStructureItem {
    pub(crate) fn render_triggers(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.triggers.is_empty() {
            return EmptyState::new(
                IconName::Workflow,
                "No triggers",
                "Nothing fires when rows in this table change.",
            )
            .into_any_element();
        }
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let weak = cx.entity().downgrade();

        let header = header_row(cx)
            .child(header_cell("ON", Some(ENABLED)))
            .child(header_cell("NAME", Some(NAME)))
            .child(header_cell("TIMING", Some(TIMING)))
            .child(header_cell("EVENTS", Some(EVENTS)))
            .child(header_cell("FUNCTION", None));

        let rows = structure.triggers.iter().enumerate().map(|(ix, trigger)| {
            let name = SharedString::from(trigger.name.to_string());
            let statement = SharedString::from(create_statement(trigger, &qualified));
            let function = SharedString::from(trigger.function.to_string());
            let enabled = trigger.enabled;
            let menu = {
                let name = name.clone();
                let statement = statement.clone();
                let function = function.clone();
                let weak = weak.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let weak = weak.clone();
                    menu.header(name.clone())
                        .item(
                            ContextMenuItem::new(if enabled {
                                "Disable trigger"
                            } else {
                                "Enable trigger"
                            })
                            .icon(if enabled {
                                IconName::Stop
                            } else {
                                IconName::Play
                            })
                            .on_click(move |_, cx| {
                                weak.update(cx, |this, cx| this.toggle_trigger(ix, cx)).ok();
                            }),
                        )
                        .entry(
                            "Copy name",
                            Some(IconName::Copy),
                            copier(name.clone(), "Trigger name"),
                        )
                        .entry(
                            "Copy definition",
                            Some(IconName::Code),
                            copier(statement.clone(), "Trigger definition"),
                        )
                        .action(
                            "Edit function…",
                            Some(IconName::Function),
                            OpenSql {
                                connection: Some(connection),
                                title: SharedString::from(format!("{function}.sql")),
                                sql: SharedString::from(function_source(&function)),
                            }
                            .boxed_clone(),
                        )
                        .separator()
                        .item(
                            ContextMenuItem::new("Drop trigger…")
                                .icon(IconName::Trash)
                                .danger()
                                .on_click(notice(
                                    NotificationLevel::Error,
                                    "Drop blocked",
                                    format!("DROP TRIGGER {name} is disabled in this preview."),
                                )),
                        )
                }
            };
            let events = trigger
                .events
                .iter()
                .map(|event| Tag::new(event.to_string()).color(Color::Info));
            row_base(("trigger-row", ix), false, cx)
                .context_menu(menu)
                .child(cell(Some(ENABLED)).child({
                    let weak = weak.clone();
                    Switch::new(("trigger-switch", ix), enabled).on_click(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.toggle_trigger(ix, cx)).ok();
                    })
                }))
                .child(
                    cell(Some(NAME)).child(
                        Label::new(name.clone())
                            .size(LabelSize::Small)
                            .mono()
                            .color(if enabled {
                                Color::Default
                            } else {
                                Color::Disabled
                            })
                            .truncate(),
                    ),
                )
                .child(
                    cell(Some(TIMING)).child(Tag::new(trigger.timing.label()).color(Color::Accent)),
                )
                .child(cell(Some(EVENTS)).flex_wrap().children(events))
                .child(
                    cell(None)
                        .child(
                            Icon::new(IconName::Function)
                                .size(IconSize::XSmall)
                                .color(Color::Muted),
                        )
                        .child(
                            Label::new(format!("{function}()"))
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        )
                        .when(!enabled, |this| {
                            this.child(
                                div()
                                    .flex_none()
                                    .child(Tag::new("DISABLED").color(Color::Warning)),
                            )
                        }),
                )
        });

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .id("structure-triggers")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }
}
