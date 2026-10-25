use actions::workspace::OpenStructure;
use domain::{ColumnDefinition, NotificationLevel};
use gpui::{Action, ClickEvent};
use ui::{ContextMenuItem, Tag, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{cell, copier, header_cell, header_row, notice, row_base},
};

const POSITION: Pixels = px(28.);
const NAME: Pixels = px(170.);
const TYPE: Pixels = px(170.);
const NULLABLE: Pixels = px(64.);
const DEFAULT: Pixels = px(170.);
const KEYS: Pixels = px(86.);
const REFERENCES: Pixels = px(130.);

fn definition(column: &ColumnDefinition) -> String {
    let mut out = format!("{} {}", column.name, column.data_type);
    if !column.nullable {
        out.push_str(" NOT NULL");
    }
    if let Some(default) = &column.default {
        out.push_str(" DEFAULT ");
        out.push_str(default);
    }
    if column.primary_key {
        out.push_str(" PRIMARY KEY");
    } else if column.unique {
        out.push_str(" UNIQUE");
    }
    if let Some(fk) = &column.foreign_key {
        out.push_str(&format!(" REFERENCES {} ({})", fk.table, fk.column));
    }
    out
}

impl TableStructureItem {
    pub(crate) fn render_columns(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let structure = self.structure.clone();
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let weak = cx.entity().downgrade();

        let header = header_row(cx)
            .child(header_cell("#", Some(POSITION)))
            .child(header_cell("NAME", Some(NAME)))
            .child(header_cell("TYPE", Some(TYPE)))
            .child(header_cell("NULL", Some(NULLABLE)))
            .child(header_cell("DEFAULT", Some(DEFAULT)))
            .child(header_cell("KEYS", Some(KEYS)))
            .child(header_cell("REFERENCES", Some(REFERENCES)))
            .child(header_cell("COMMENT", None));

        let rows = structure.columns.iter().enumerate().map(|(ix, column)| {
            let selected = self.selected_column == Some(ix);
            let name = SharedString::from(column.name.to_string());
            let def = SharedString::from(definition(column));
            let fk_target = column.foreign_key.as_ref().map(|fk| {
                (
                    SharedString::from(fk.table.to_string()),
                    SharedString::from(fk.column.to_string()),
                )
            });

            let keys = h_flex()
                .gap_1()
                .when(column.primary_key, |this| {
                    this.child(Tag::new("PK").color(Color::Warning))
                })
                .when(column.foreign_key.is_some(), |this| {
                    this.child(Tag::new("FK").color(Color::Info))
                })
                .when(column.unique && !column.primary_key, |this| {
                    this.child(Tag::new("UQ").color(Color::Accent))
                });

            let references = match fk_target.clone() {
                Some((table, target)) => h_flex()
                    .id(("fk-link", ix))
                    .min_w_0()
                    .gap_1()
                    .cursor_pointer()
                    .text_color(colors.link)
                    .hover(|this| this.underline())
                    .child(Icon::new(IconName::Link).size(IconSize::XSmall).color(Color::Custom(colors.link)))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(12.))
                            .ellipsis()
                            .child(format!("{table}.{target}")),
                    )
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        window.dispatch_action(
                            OpenStructure {
                                connection,
                                name: table.clone(),
                            }
                            .boxed_clone(),
                            cx,
                        )
                    })
                    .into_any_element(),
                None => Label::new("—")
                    .size(LabelSize::Small)
                    .color(Color::Placeholder)
                    .into_any_element(),
            };

            let menu = {
                let name = name.clone();
                let def = def.clone();
                let qualified = qualified.clone();
                let fk_target = fk_target.clone();
                move |menu: ContextMenu, _: &mut Window, _: &mut Context<ContextMenu>| {
                    let menu = menu
                        .header(name.clone())
                        .entry("Copy name", Some(IconName::Copy), copier(name.clone(), "Column name"))
                        .entry(
                            "Copy definition",
                            Some(IconName::Code),
                            copier(def.clone(), "Column definition"),
                        )
                        .entry(
                            "Add index on column",
                            Some(IconName::Zap),
                            notice(
                                NotificationLevel::Success,
                                "Index creation queued",
                                format!(
                                    "CREATE INDEX CONCURRENTLY ON {qualified} ({name}); will run in the background."
                                ),
                            ),
                        );
                    let menu = match fk_target.clone() {
                        Some((table, _)) => menu.action(
                            format!("Open {table} structure"),
                            Some(IconName::Table2),
                            OpenStructure {
                                connection,
                                name: table,
                            }
                            .boxed_clone(),
                        ),
                        None => menu,
                    };
                    menu.separator()
                        .item(
                            ContextMenuItem::new("Rename…")
                                .icon(IconName::Pencil)
                                .on_click(notice(
                                    NotificationLevel::Warning,
                                    "Rename staged",
                                    format!(
                                        "Renaming {name} breaks 3 dependent views; review before applying."
                                    ),
                                )),
                        )
                        .item(
                            ContextMenuItem::new("Drop column…")
                                .icon(IconName::Trash)
                                .danger()
                                .on_click(notice(
                                    NotificationLevel::Error,
                                    "Drop column blocked",
                                    format!(
                                        "ALTER TABLE {qualified} DROP COLUMN {name} needs owner privileges."
                                    ),
                                )),
                        )
                }
            };

            row_base(("column-row", ix), selected, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.selected_column = if this.selected_column == Some(ix) {
                        None
                    } else {
                        Some(ix)
                    };
                    cx.notify();
                }))
                .context_menu(menu)
                .child(
                    cell(Some(POSITION)).child(
                        Label::new(column.position.to_string())
                            .size(LabelSize::XSmall)
                            .mono()
                            .color(Color::Placeholder),
                    ),
                )
                .child(
                    cell(Some(NAME))
                        .when(column.primary_key, |this| {
                            this.child(
                                Icon::new(IconName::Key)
                                    .size(IconSize::XSmall)
                                    .color(Color::Warning),
                            )
                        })
                        .child(Label::new(name.clone()).size(LabelSize::Small).medium().truncate()),
                )
                .child(
                    cell(Some(TYPE)).child(
                        Label::new(column.data_type.to_string())
                            .size(LabelSize::Small)
                            .mono()
                            .color(Color::Custom(cx.theme().syntax.type_name))
                            .truncate(),
                    ),
                )
                .child(cell(Some(NULLABLE)).child({
                    let weak = weak.clone();
                    Checkbox::new(("nullable", ix), column.nullable).on_click(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.toggle_nullable(ix, cx)).ok();
                    })
                }))
                .child(cell(Some(DEFAULT)).child(match &column.default {
                    Some(default) => Label::new(default.to_string())
                        .size(LabelSize::Small)
                        .mono()
                        .color(Color::Muted)
                        .truncate(),
                    None => Label::new("—").size(LabelSize::Small).color(Color::Placeholder),
                }))
                .child(cell(Some(KEYS)).child(keys))
                .child(cell(Some(REFERENCES)).child(references))
                .child(cell(None).child(match &column.comment {
                    Some(comment) => Label::new(comment.to_string())
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .truncate(),
                    None => Label::new("").size(LabelSize::Small),
                }))
        });

        let primary = structure.columns.iter().filter(|c| c.primary_key).count();
        let foreign = structure
            .columns
            .iter()
            .filter(|c| c.foreign_key.is_some())
            .count();
        let nullable = structure.columns.iter().filter(|c| c.nullable).count();

        v_flex()
            .size_full()
            .child(header)
            .child(
                v_flex()
                    .id("structure-columns")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_none()
                    .h(px(34.))
                    .px_4()
                    .gap_3()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .bg(colors.surface)
                    .child(
                        Label::new(format!(
                            "{} columns · {primary} primary key · {foreign} foreign keys · {nullable} nullable",
                            structure.columns.len()
                        ))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("add-column", "Add column…")
                            .icon(IconName::Plus)
                            .size(ButtonSize::Compact)
                            .style(ButtonStyle::Ghost)
                            .on_click({
                                let qualified = qualified.clone();
                                move |_, _, cx| {
                                    session::notify(
                                        cx,
                                        NotificationLevel::Info,
                                        "New column draft",
                                        format!("ALTER TABLE {qualified} ADD COLUMN new_column text; opened as draft."),
                                    )
                                }
                            }),
                    ),
            )
    }
}
