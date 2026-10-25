use actions::workspace::OpenSql;
use domain::{IndexDefinition, NotificationLevel};
use gpui::Action;
use ui::{ContextMenuItem, EmptyState, ProgressBar, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, header_cell, header_row, notice, row_base, thousands},
};

const NAME: Pixels = px(220.);
const COLUMNS: Pixels = px(230.);
const FLAGS: Pixels = px(120.);
const METHOD: Pixels = px(70.);
const SIZE: Pixels = px(80.);

fn create_statement(index: &IndexDefinition, table: &str) -> String {
    let unique = if index.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {table} USING {} ({});",
        index.name,
        index.method,
        index
            .columns
            .iter()
            .map(|c| c.as_ref())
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
                "No indexes",
                "This table is scanned sequentially. Add an index from a column's context menu.",
            )
            .into_any_element();
        }
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let weak = cx.entity().downgrade();
        let max_scans = structure
            .indexes
            .iter()
            .map(|index| index.scans)
            .max()
            .unwrap_or(1)
            .max(1);

        let header = header_row(cx)
            .child(header_cell("NAME", Some(NAME)))
            .child(header_cell("COLUMNS", Some(COLUMNS)))
            .child(header_cell("FLAGS", Some(FLAGS)))
            .child(header_cell("METHOD", Some(METHOD)))
            .child(header_cell("SIZE", Some(SIZE)))
            .child(header_cell("SCANS", None));

        let rows = structure.indexes.iter().enumerate().map(|(ix, index)| {
            let name = SharedString::from(index.name.to_string());
            let statement = SharedString::from(create_statement(index, &qualified));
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
                let qualified = qualified.clone();
                let primary = index.primary;
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    menu.header(name.clone())
                        .entry(
                            "Copy name",
                            Some(IconName::Copy),
                            copier(name.clone(), "Index name"),
                        )
                        .entry(
                            "Copy CREATE INDEX",
                            Some(IconName::Code),
                            copier(statement.clone(), "Index definition"),
                        )
                        .action(
                            "Open in editor",
                            Some(IconName::FilePlus),
                            OpenSql {
                                connection: Some(connection),
                                title: SharedString::from(format!("{name}.sql")),
                                sql: statement.clone(),
                            }
                            .boxed_clone(),
                        )
                        .entry(
                            "Reindex",
                            Some(IconName::RefreshCcw),
                            notice(
                                NotificationLevel::Success,
                                "Reindex scheduled",
                                format!("REINDEX INDEX CONCURRENTLY {name} on {qualified}."),
                            ),
                        )
                        .separator()
                        .item(
                            ContextMenuItem::new("Drop index…")
                                .icon(IconName::Trash)
                                .danger()
                                .disabled(primary)
                                .on_click(notice(
                                    NotificationLevel::Error,
                                    "Drop index blocked",
                                    format!("DROP INDEX {name} is disabled in this preview."),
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
                        })
                        .when(!index.primary && !index.unique, |this| {
                            this.child(Tag::new("INDEX"))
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
                .child(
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
                        ),
                )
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
