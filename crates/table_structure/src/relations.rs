use actions::workspace::{OpenStructure, OpenTable};
use domain::{ForeignKeyDefinition, ObjectKind};
use gpui::Action;
use ui::{EmptyState, Tag, prelude::*};

use crate::{
    constraints::constraint_actions,
    diagram::RelationsView,
    item::TableStructureItem,
    util::{copier, join, unqualified},
};

fn alter_statement(driver: domain::DriverKind, table: &str, fk: &ForeignKeyDefinition) -> String {
    let list = |columns: &[std::sync::Arc<str>]| {
        columns
            .iter()
            .map(|column| crate::util::sql_ident(driver, column))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "ALTER TABLE {} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {};",
        crate::util::sql_table(driver, table),
        crate::util::sql_ident(driver, &fk.name),
        list(&fk.columns),
        crate::util::sql_table(driver, &fk.references_table),
        list(&fk.references_columns),
        fk.on_delete.label(),
        fk.on_update.label()
    )
}

impl TableStructureItem {
    pub(crate) fn render_relations(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.foreign_keys.is_empty() {
            return EmptyState::new(
                IconName::Link,
                t("No foreign keys"),
                t("This table does not reference other tables."),
            )
            .into_any_element();
        }
        let colors = cx.theme().colors;
        let qualified = SharedString::from(self.qualified_name());
        let driver = self.driver(cx).unwrap_or(domain::DriverKind::Postgres);
        let connection = self.connection;
        let sql = self.is_sql(cx);

        let list = structure.foreign_keys.iter().enumerate().map(|(ix, fk)| {
            let name = SharedString::from(fk.name.to_string());
            let target = SharedString::from(unqualified(&fk.references_table).to_string());
            let statement = SharedString::from(alter_statement(driver, &qualified, fk));
            let menu = {
                let name = name.clone();
                let target = target.clone();
                let statement = statement.clone();
                let qualified = qualified.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let menu = menu
                        .header(name.clone())
                        .action(
                            tf("Open {} structure", &[&target]),
                            Some(IconName::Table2),
                            OpenStructure {
                                connection,
                                name: target.clone(),
                            }
                            .boxed_clone(),
                        )
                        .action(
                            tf("Open {} data", &[&target]),
                            Some(IconName::Table),
                            OpenTable {
                                connection,
                                name: target.clone(),
                                kind: ObjectKind::Table,
                            }
                            .boxed_clone(),
                        )
                        .separator()
                        .entry(t("Copy name"), Some(IconName::Copy), copier(name.clone()))
                        .entry(
                            t("Copy definition"),
                            Some(IconName::Code),
                            copier(statement.clone()),
                        );
                    if !sql {
                        return menu;
                    }
                    constraint_actions(menu, connection, driver, &qualified, &name)
                }
            };
            h_flex()
                .id(("fk-row", ix))
                .w_full()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.surface)
                .hover(|this| this.bg(colors.element_hover))
                .context_menu(menu)
                .child(
                    Icon::new(IconName::Link)
                        .size(IconSize::Small)
                        .color(Color::Info),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            Label::new(name.clone())
                                .size(LabelSize::Small)
                                .mono()
                                .medium(),
                        )
                        .child(
                            Label::new(format!(
                                "({}) → {} ({})",
                                join(&fk.columns, ", "),
                                fk.references_table,
                                join(&fk.references_columns, ", ")
                            ))
                            .size(LabelSize::XSmall)
                            .mono()
                            .color(Color::Muted)
                            .truncate(),
                        ),
                )
                .child(
                    Tag::new(format!("ON DELETE {}", fk.on_delete.label())).color(Color::Warning),
                )
                .child(Tag::new(format!("ON UPDATE {}", fk.on_update.label())))
                .child(
                    Button::new(("fk-open", ix), target.clone())
                        .icon(IconName::ExternalLink)
                        .size(ButtonSize::Compact)
                        .style(ButtonStyle::Ghost)
                        .tooltip(t("Open referenced structure"))
                        .on_click({
                            let target = target.clone();
                            move |_, window, cx| {
                                window.dispatch_action(
                                    OpenStructure {
                                        connection,
                                        name: target.clone(),
                                    }
                                    .boxed_clone(),
                                    cx,
                                )
                            }
                        }),
                )
        });

        let view = self.relations_view;
        let views = [RelationsView::Diagram, RelationsView::List];
        let toolbar = h_flex()
            .w_full()
            .flex_none()
            .px_4()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(colors.border_variant)
            .child(
                views
                    .into_iter()
                    .fold(
                        SegmentedControl::new("relations-view").size(ButtonSize::Compact),
                        |control, view| {
                            control.option(
                                match view {
                                    RelationsView::Diagram => t("Diagram"),
                                    RelationsView::List => t("List"),
                                },
                                None,
                            )
                        },
                    )
                    .selected(views.iter().position(|item| *item == view).unwrap_or(0))
                    .on_select({
                        let weak = cx.entity().downgrade();
                        move |ix, _, cx| {
                            if let Some(view) = views.get(ix).copied() {
                                weak.update(cx, |this, cx| {
                                    this.relations_view = view;
                                    cx.notify();
                                })
                                .ok();
                            }
                        }
                    }),
            )
            .child(
                Label::new(ui::tf(
                    "{} foreign keys to {} tables",
                    &[
                        &structure.foreign_keys.len(),
                        &structure
                            .foreign_keys
                            .iter()
                            .map(|fk| fk.references_table.as_ref())
                            .collect::<std::collections::BTreeSet<_>>()
                            .len(),
                    ],
                ))
                .size(LabelSize::Small)
                .color(Color::Muted),
            );
        let body = match view {
            RelationsView::Diagram => self.render_diagram(cx),
            RelationsView::List => v_flex()
                .id("structure-relations")
                .size_full()
                .overflow_y_scroll()
                .p_4()
                .gap_2()
                .children(list)
                .into_any_element(),
        };
        v_flex()
            .size_full()
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
