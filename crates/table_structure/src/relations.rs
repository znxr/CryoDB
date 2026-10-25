use actions::workspace::{OpenStructure, OpenTable};
use domain::{ForeignKeyDefinition, ObjectKind};
use gpui::Action;
use ui::{EmptyState, Tag, prelude::*};

use crate::{
    constraints::constraint_actions,
    item::TableStructureItem,
    util::{card, card_title, copier, join, unqualified},
};

fn alter_statement(table: &str, fk: &ForeignKeyDefinition) -> String {
    format!(
        "ALTER TABLE {table} ADD CONSTRAINT {} FOREIGN KEY ({}) REFERENCES {} ({}) ON DELETE {} ON UPDATE {};",
        fk.name,
        join(&fk.columns, ", "),
        fk.references_table,
        join(&fk.references_columns, ", "),
        fk.on_delete.label(),
        fk.on_update.label()
    )
}

fn table_box(
    id: impl Into<ElementId>,
    title: SharedString,
    columns: Vec<(SharedString, bool)>,
    primary: bool,
    cx: &App,
) -> Stateful<Div> {
    let colors = cx.theme().colors;
    v_flex()
        .id(id)
        .flex_none()
        .w(px(200.))
        .rounded_md()
        .border_1()
        .border_color(if primary {
            colors.border_focused
        } else {
            colors.border
        })
        .bg(colors.elevated)
        .overflow_hidden()
        .child(
            h_flex()
                .w_full()
                .gap_1p5()
                .px_2()
                .h(px(26.))
                .bg(if primary {
                    colors.accent_muted
                } else {
                    colors.element
                })
                .border_b_1()
                .border_color(colors.border_variant)
                .child(
                    Icon::new(IconName::Table2)
                        .size(IconSize::XSmall)
                        .color(if primary { Color::Accent } else { Color::Muted }),
                )
                .child(
                    Label::new(title)
                        .size(LabelSize::Small)
                        .semibold()
                        .truncate(),
                ),
        )
        .child(
            v_flex()
                .py_1()
                .children(columns.into_iter().map(|(name, key)| {
                    h_flex()
                        .px_2()
                        .h(px(20.))
                        .gap_1p5()
                        .child(
                            Icon::new(if key { IconName::Key } else { IconName::Link })
                                .size(IconSize::XSmall)
                                .color(if key { Color::Warning } else { Color::Info }),
                        )
                        .child(Label::new(name).size(LabelSize::XSmall).mono())
                })),
        )
}

impl TableStructureItem {
    pub(crate) fn render_relations(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.foreign_keys.is_empty() {
            return EmptyState::new(
                IconName::Link,
                "No foreign keys",
                "This table does not reference other tables.",
            )
            .into_any_element();
        }
        let colors = cx.theme().colors;
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let sql = self.is_sql(cx);

        let list = structure.foreign_keys.iter().enumerate().map(|(ix, fk)| {
            let name = SharedString::from(fk.name.to_string());
            let target = SharedString::from(unqualified(&fk.references_table).to_string());
            let statement = SharedString::from(alter_statement(&qualified, fk));
            let menu = {
                let name = name.clone();
                let target = target.clone();
                let statement = statement.clone();
                let qualified = qualified.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let menu = menu
                        .header(name.clone())
                        .action(
                            format!("Open {target} structure"),
                            Some(IconName::Table2),
                            OpenStructure {
                                connection,
                                name: target.clone(),
                            }
                            .boxed_clone(),
                        )
                        .action(
                            format!("Open {target} data"),
                            Some(IconName::Table),
                            OpenTable {
                                connection,
                                name: target.clone(),
                                kind: ObjectKind::Table,
                            }
                            .boxed_clone(),
                        )
                        .separator()
                        .entry("Copy name", Some(IconName::Copy), copier(name.clone()))
                        .entry(
                            "Copy definition",
                            Some(IconName::Code),
                            copier(statement.clone()),
                        );
                    if !sql {
                        return menu;
                    }
                    constraint_actions(menu, connection, &qualified, &name)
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
                        .tooltip("Open referenced structure")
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

        let mut own_columns: Vec<(SharedString, bool)> = structure
            .columns
            .iter()
            .filter(|column| column.primary_key)
            .map(|column| (SharedString::from(column.name.to_string()), true))
            .collect();
        for fk in &structure.foreign_keys {
            for column in &fk.columns {
                own_columns.push((SharedString::from(column.to_string()), false));
            }
        }

        let line = colors.border_focused;
        let branches = structure.foreign_keys.iter().enumerate().map(|(ix, fk)| {
            let target = SharedString::from(unqualified(&fk.references_table).to_string());
            let columns = fk
                .references_columns
                .iter()
                .map(|column| (SharedString::from(column.to_string()), true))
                .collect();
            h_flex()
                .items_center()
                .child(
                    v_flex()
                        .w(px(170.))
                        .flex_none()
                        .items_center()
                        .gap_0p5()
                        .child(
                            Label::new(format!(
                                "{} → {}",
                                join(&fk.columns, ", "),
                                join(&fk.references_columns, ", ")
                            ))
                            .size(LabelSize::XSmall)
                            .mono()
                            .color(Color::Accent)
                            .truncate(),
                        )
                        .child(
                            h_flex()
                                .w_full()
                                .child(div().size(px(6.)).rounded_full().bg(line))
                                .child(div().flex_1().h(px(1.5)).bg(line))
                                .child(
                                    Icon::new(IconName::ChevronRight)
                                        .size(IconSize::XSmall)
                                        .color(Color::Accent),
                                ),
                        )
                        .child(
                            Label::new(format!(
                                "on delete {}",
                                fk.on_delete.label().to_lowercase()
                            ))
                            .size(LabelSize::XSmall)
                            .color(Color::Placeholder),
                        ),
                )
                .child(
                    table_box(
                        ("diagram-target", ix),
                        SharedString::from(fk.references_table.to_string()),
                        columns,
                        false,
                        cx,
                    )
                    .cursor_pointer()
                    .hover(|this| this.border_color(line))
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(
                            OpenStructure {
                                connection,
                                name: target.clone(),
                            }
                            .boxed_clone(),
                            cx,
                        )
                    }),
                )
        });

        let diagram = card(cx)
            .child(card_title("Relationship diagram", IconName::Workflow))
            .child(
                div().id("diagram-scroll").overflow_x_scroll().child(
                    h_flex()
                        .items_center()
                        .p_2()
                        .child(table_box(
                            "diagram-self",
                            qualified.clone(),
                            own_columns,
                            true,
                            cx,
                        ))
                        .child(div().w(px(24.)).h(px(1.5)).bg(line))
                        .child(
                            v_flex()
                                .gap_3()
                                .py_2()
                                .border_l_2()
                                .border_color(line)
                                .children(branches),
                        ),
                ),
            );

        v_flex()
            .id("structure-relations")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(v_flex().gap_2().children(list))
            .child(diagram)
            .into_any_element()
    }
}
