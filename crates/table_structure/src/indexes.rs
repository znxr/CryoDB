use domain::IndexDefinition;
use ui::{ContextMenuItem, EmptyState, ProgressBar, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, draft, header_cell, header_row, row_base, thousands},
};

const NAME: Pixels = px(220.);
const COLUMNS: Pixels = px(230.);
const FLAGS: Pixels = px(120.);
const METHOD: Pixels = px(70.);
const SIZE: Pixels = px(80.);

fn create_statement(driver: domain::DriverKind, index: &IndexDefinition, table: &str) -> String {
    let unique = if index.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {} ({});",
        crate::util::sql_ident(driver, &index.name),
        crate::util::sql_table(driver, table),
        index
            .columns
            .iter()
            .map(|column| crate::util::sql_ident(driver, column))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

impl TableStructureItem {
    pub(crate) fn render_indexes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let structure = self.structure.clone();
        if structure.indexes.is_empty() {
            return EmptyState::new(
                IconName::Zap,
                t("No indexes"),
                t("Add one from a column's context menu."),
            )
            .into_any_element();
        }
        let qualified = SharedString::from(self.qualified_name());
        let driver = self.driver(cx).unwrap_or(domain::DriverKind::Postgres);
        let connection = self.connection;
        let sql = self.is_sql(cx);
        let tracked = self.tracks_index_usage(cx);
        let weak = cx.entity().downgrade();
        let max_scans = structure
            .indexes
            .iter()
            .map(|index| index.scans)
            .max()
            .unwrap_or(1)
            .max(1);

        let header = header_row(cx)
            .child(header_cell(t("NAME"), Some(NAME)))
            .child(header_cell(t("COLUMNS"), Some(COLUMNS)))
            .child(header_cell(t("FLAGS"), Some(FLAGS)))
            .child(header_cell(t("METHOD"), Some(METHOD)))
            .child(header_cell(t("SIZE"), Some(SIZE)))
            .child(header_cell(t("SCANS"), None));

        let rows = structure.indexes.iter().enumerate().map(|(ix, index)| {
            let name = SharedString::from(index.name.to_string());
            let statement = SharedString::from(create_statement(driver, index, &qualified));
            let usage = index.scans as f32 / max_scans as f32;

            let chips = index.columns.iter().enumerate().map(|(cix, column)| {
                let weak = weak.clone();
                let column_name = column.clone();
                Chip::new(("index-column", cix), column.to_string())
                    .icon(IconName::Columns)
                    .on_click(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.select_column(&column_name, cx))
                            .ok();
                    })
            });

            let menu = {
                let name = name.clone();
                let statement = statement.clone();
                let primary = index.primary;
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let menu = menu
                        .header(name.clone())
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
                    menu.action(
                        t("Reindex…"),
                        Some(IconName::RefreshCcw),
                        draft(
                            connection,
                            format!("reindex-{name}.sql"),
                            format!("REINDEX INDEX {};", crate::util::sql_ident(driver, &name)),
                        ),
                    )
                    .separator()
                    .item(
                        ContextMenuItem::new(t("Drop index…"))
                            .icon(IconName::Trash)
                            .danger()
                            .disabled(primary)
                            .action(draft(
                                connection,
                                format!("drop-{name}.sql"),
                                format!("DROP INDEX {};", crate::util::sql_ident(driver, &name)),
                            )),
                    )
                }
            };

            row_base(("index-row", ix), false, cx)
                .py_1()
                .context_menu(menu)
                .child(
                    cell(Some(NAME))
                        .when(index.primary, |this| {
                            this.child(
                                Icon::new(IconName::Key)
                                    .size(IconSize::XSmall)
                                    .color(Color::Warning),
                            )
                        })
                        .child(
                            Label::new(name.clone())
                                .size(LabelSize::Small)
                                .mono()
                                .truncate(),
                        ),
                )
                .child(cell(Some(COLUMNS)).flex_wrap().children(chips))
                .child(
                    cell(Some(FLAGS))
                        .when(index.primary, |this| {
                            this.child(Tag::new("PRIMARY").color(Color::Warning))
                        })
                        .when(index.unique, |this| {
                            this.child(Tag::new("UNIQUE").color(Color::Accent))
                        }),
                )
                .child(
                    cell(Some(METHOD)).child(Tag::new(index.method.to_string()).color(Color::Info)),
                )
                .child(
                    cell(Some(SIZE)).child(
                        Label::new(index.size.to_string())
                            .size(LabelSize::Small)
                            .mono()
                            .color(Color::Muted),
                    ),
                )
                .child(if !tracked {
                    cell(None)
                        .child(
                            Label::new(t("not tracked"))
                                .size(LabelSize::XSmall)
                                .color(Color::Placeholder),
                        )
                        .into_any_element()
                } else {
                    cell(None)
                        .gap_2()
                        .child(
                            div().w(px(120.)).flex_none().child(
                                ProgressBar::new(usage)
                                    .color(if index.scans == 0 {
                                        Color::Warning
                                    } else {
                                        Color::Accent
                                    })
                                    .height(px(6.)),
                            ),
                        )
                        .child(
                            Label::new(if index.scans == 0 {
                                "unused".to_string()
                            } else {
                                thousands(index.scans)
                            })
                            .size(LabelSize::XSmall)
                            .mono()
                            .color(if index.scans == 0 {
                                Color::Warning
                            } else {
                                Color::Muted
                            }),
                        )
                        .into_any_element()
                })
        });

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .id("structure-indexes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .into_any_element()
    }
}
