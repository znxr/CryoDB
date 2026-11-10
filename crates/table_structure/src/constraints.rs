use domain::ConstraintKind;
use ui::{ContextMenuItem, EmptyState, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, draft, header_cell, header_row, row_base},
};

const KIND: Pixels = px(90.);
const NAME: Pixels = px(240.);

fn kind_color(kind: ConstraintKind) -> Color {
    match kind {
        ConstraintKind::Check => Color::Info,
        ConstraintKind::Unique => Color::Accent,
        ConstraintKind::Exclusion => Color::Warning,
        ConstraintKind::NotNull => Color::Muted,
    }
}

pub(crate) fn constraint_actions(
    menu: ContextMenu,
    connection: domain::ConnectionId,
    driver: domain::DriverKind,
    table: &str,
    name: &str,
) -> ContextMenu {
    let table = crate::util::sql_table(driver, table);
    let quoted = crate::util::sql_ident(driver, name);
    menu.action(
        t("Validate…"),
        Some(IconName::CheckCircle),
        draft(
            connection,
            format!("validate-{name}.sql"),
            format!("ALTER TABLE {table} VALIDATE CONSTRAINT {quoted};"),
        ),
    )
    .separator()
    .item(
        ContextMenuItem::new(t("Drop constraint…"))
            .icon(IconName::Trash)
            .danger()
            .action(draft(
                connection,
                format!("drop-{name}.sql"),
                format!("ALTER TABLE {table} DROP CONSTRAINT {quoted};"),
            )),
    )
}

impl TableStructureItem {
    pub(crate) fn render_constraints(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.constraints.is_empty() {
            return EmptyState::new(
                IconName::Shield,
                t("No constraints"),
                t("This table has no check, unique or exclusion constraints."),
            )
            .into_any_element();
        }
        let syntax = cx.theme().syntax;
        let qualified = SharedString::from(self.qualified_name());
        let driver = self.driver(cx).unwrap_or(domain::DriverKind::Postgres);
        let connection = self.connection;
        let sql = self.is_sql(cx);

        let header = header_row(cx)
            .child(header_cell(t("KIND"), Some(KIND)))
            .child(header_cell(t("NAME"), Some(NAME)))
            .child(header_cell(t("DEFINITION"), None));

        let rows = structure
            .constraints
            .iter()
            .enumerate()
            .map(|(ix, constraint)| {
                let name = SharedString::from(constraint.name.to_string());
                let definition = SharedString::from(constraint.definition.to_string());
                let highlighted = syntax::highlight_line(&constraint.definition);
                let menu = {
                    let name = name.clone();
                    let definition = definition.clone();
                    let qualified = qualified.clone();
                    move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                        let menu = menu
                            .header(name.clone())
                            .entry(t("Copy name"), Some(IconName::Copy), copier(name.clone()))
                            .entry(
                                t("Copy definition"),
                                Some(IconName::Code),
                                copier(definition.clone()),
                            );
                        if !sql {
                            return menu;
                        }
                        constraint_actions(menu, connection, driver, &qualified, &name)
                    }
                };
                row_base(("constraint-row", ix), false, cx)
                    .context_menu(menu)
                    .child(cell(Some(KIND)).child(
                        Tag::new(constraint.kind.label()).color(kind_color(constraint.kind)),
                    ))
                    .child(
                        cell(Some(NAME)).child(
                            Label::new(name.clone())
                                .size(LabelSize::Small)
                                .mono()
                                .truncate(),
                        ),
                    )
                    .child(
                        cell(None).child(
                            div()
                                .font_mono(cx)
                                .text_size(px(12.))
                                .text_color(syntax.identifier)
                                .min_w_0()
                                .ellipsis()
                                .child(syntax::styled_line(&highlighted, &syntax)),
                        ),
                    )
            });

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .id("structure-constraints")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }
}
