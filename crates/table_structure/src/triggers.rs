use domain::TriggerDefinition;
use ui::{ContextMenuItem, EmptyState, Switch, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, draft, header_cell, header_row, row_base},
};

const ENABLED: Pixels = px(54.);
const NAME: Pixels = px(220.);
const TIMING: Pixels = px(90.);
const EVENTS: Pixels = px(220.);

fn create_statement(
    driver: domain::DriverKind,
    trigger: &TriggerDefinition,
    table: &str,
) -> String {
    const EVENTS: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "TRUNCATE"];
    let events = trigger
        .events
        .iter()
        .map(|event| event.to_ascii_uppercase())
        .filter(|event| EVENTS.contains(&event.as_str()))
        .collect::<Vec<_>>()
        .join(" OR ");
    let function = trigger
        .function
        .trim_end_matches("()")
        .split('.')
        .map(|part| crate::util::sql_ident(driver, part.trim_matches('"')))
        .collect::<Vec<_>>()
        .join(".");
    format!(
        "CREATE TRIGGER {}\n  {} {events} ON {}\n  FOR EACH ROW EXECUTE FUNCTION {function}();",
        crate::util::sql_ident(driver, &trigger.name),
        trigger.timing.label(),
        crate::util::sql_table(driver, table),
    )
}

impl TableStructureItem {
    pub(crate) fn render_triggers(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.triggers.is_empty() {
            return EmptyState::new(
                IconName::Workflow,
                t("No triggers"),
                t("Nothing fires when rows in this table change."),
            )
            .into_any_element();
        }
        let qualified = SharedString::from(self.qualified_name());
        let driver = self.driver(cx).unwrap_or(domain::DriverKind::Postgres);
        let connection = self.connection;
        let sql = self.is_sql(cx);
        let weak = cx.entity().downgrade();

        let header = header_row(cx)
            .child(header_cell(t("ON"), Some(ENABLED)))
            .child(header_cell(t("NAME"), Some(NAME)))
            .child(header_cell(t("TIMING"), Some(TIMING)))
            .child(header_cell(t("EVENTS"), Some(EVENTS)))
            .child(header_cell(t("FUNCTION"), None));

        let rows = structure.triggers.iter().enumerate().map(|(ix, trigger)| {
            let name = SharedString::from(trigger.name.to_string());
            let statement = SharedString::from(create_statement(driver, trigger, &qualified));
            let function = SharedString::from(trigger.function.to_string());
            let enabled = trigger.enabled;
            let togglable = self.trigger_statement(ix, cx).is_some();
            let menu = {
                let name = name.clone();
                let statement = statement.clone();
                let qualified = qualified.clone();
                let weak = weak.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let weak = weak.clone();
                    let menu = menu
                        .header(name.clone())
                        .item(
                            ContextMenuItem::new(if enabled {
                                t("Disable trigger")
                            } else {
                                t("Enable trigger")
                            })
                            .icon(if enabled {
                                IconName::Stop
                            } else {
                                IconName::Play
                            })
                            .disabled(!togglable)
                            .on_click(move |_, cx| {
                                weak.update(cx, |this, cx| this.toggle_trigger(ix, cx)).ok();
                            }),
                        )
                        .entry(t("Copy name"), Some(IconName::Copy), copier(name.clone()))
                        .entry(
                            t("Copy definition"),
                            Some(IconName::Code),
                            copier(statement.clone()),
                        )
                        .action(
                            t("Open in editor"),
                            Some(IconName::FilePlus),
                            draft(connection, format!("{name}.sql"), statement.clone()),
                        );
                    if !sql {
                        return menu;
                    }
                    menu.separator().item(
                        ContextMenuItem::new(t("Drop trigger…"))
                            .icon(IconName::Trash)
                            .danger()
                            .action(draft(
                                connection,
                                format!("drop-{name}.sql"),
                                format!(
                                    "DROP TRIGGER {} ON {};",
                                    crate::util::sql_ident(driver, &name),
                                    crate::util::sql_table(driver, &qualified)
                                ),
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
                    div().when(!togglable, |this| this.opacity(0.5)).child(
                        Switch::new(("trigger-switch", ix), enabled).on_click(move |_, _, cx| {
                            if togglable {
                                weak.update(cx, |this, cx| this.toggle_trigger(ix, cx)).ok();
                            }
                        }),
                    )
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
                            Label::new(function.clone())
                                .size(LabelSize::Small)
                                .mono()
                                .color(Color::Muted)
                                .truncate(),
                        ),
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
