use actions::workspace::OpenTable;
use domain::{DriverKind, QueryLanguage, TableKind};
use gpui::{Action, ClickEvent};
use ui::{ContextMenuItem, Tag, deploy_context_menu, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{copier, draft, thousands},
};

fn meta(icon: IconName, text: impl Into<SharedString>) -> Div {
    h_flex()
        .gap_1()
        .child(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
        .child(Label::new(text).size(LabelSize::XSmall).color(Color::Muted))
}

const PREVIEW_ROWS: usize = 500;

fn select_all(
    driver: Option<DriverKind>,
    language: QueryLanguage,
    quoted: &str,
    raw: &str,
) -> String {
    match (language, driver) {
        (QueryLanguage::MongoQuery, _) => {
            format!("db.getCollection({raw:?}).find({{}}).limit({PREVIEW_ROWS})")
        }
        (QueryLanguage::RedisCommands, _) => format!("SCAN 0 MATCH {raw} COUNT {PREVIEW_ROWS}"),
        (_, Some(DriverKind::SqlServer)) => format!("SELECT TOP {PREVIEW_ROWS} *\nFROM {quoted};"),
        (_, Some(DriverKind::Oracle)) => {
            format!("SELECT *\nFROM {quoted}\nFETCH FIRST {PREVIEW_ROWS} ROWS ONLY;")
        }
        _ => format!("SELECT *\nFROM {quoted}\nLIMIT {PREVIEW_ROWS};"),
    }
}

fn drop_keyword(kind: TableKind) -> &'static str {
    match kind {
        TableKind::Table => "TABLE",
        TableKind::View => "VIEW",
        TableKind::MaterializedView => "MATERIALIZED VIEW",
    }
}

impl TableStructureItem {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let structure = self.structure.clone();
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let kind = self.object_kind();
        let table = self.table.clone();
        let select = select_all(
            self.driver(cx),
            self.language(cx),
            &self.quoted_name(cx),
            &structure.name,
        );
        let loaded = self.loaded;
        let sql = self.is_sql(cx);
        let table_kind = structure.kind;
        let comment = structure.comment.clone();

        let refresh = if self.refreshing {
            h_flex()
                .h(ButtonSize::Compact.height())
                .px_2()
                .gap_1()
                .rounded_md()
                .border_1()
                .border_color(colors.border)
                .child(Spinner::new().size(IconSize::XSmall).id("refresh-spinner"))
                .child(Label::new("Refreshing…").size(LabelSize::Small))
                .into_any_element()
        } else {
            Button::new("structure-refresh", "Refresh")
                .icon(IconName::Refresh)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)))
                .into_any_element()
        };

        let more_menu = {
            let qualified = qualified.clone();
            let table = table.clone();
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let qualified = qualified.clone();
                let select = select.clone();
                let table = table.clone();
                deploy_context_menu(event.position(), window, cx, move |menu, _, _| {
                    let menu = menu
                        .header(qualified.clone())
                        .action(
                            "Query in new tab",
                            Some(IconName::FilePlus),
                            draft(connection, format!("{table}.sql"), select.clone()),
                        )
                        .entry(
                            "Copy qualified name",
                            Some(IconName::Copy),
                            copier(qualified.clone()),
                        );
                    if !sql {
                        return menu;
                    }
                    let menu = menu.separator();
                    let menu = if table_kind == TableKind::Table {
                        menu.item(
                            ContextMenuItem::new("Truncate table…")
                                .icon(IconName::Minus)
                                .danger()
                                .action(draft(
                                    connection,
                                    format!("truncate-{table}.sql"),
                                    format!("TRUNCATE TABLE {qualified};"),
                                )),
                        )
                    } else {
                        menu
                    };
                    let keyword = drop_keyword(table_kind);
                    menu.item(
                        ContextMenuItem::new(format!("Drop {}…", keyword.to_lowercase()))
                            .icon(IconName::Trash)
                            .danger()
                            .action(draft(
                                connection,
                                format!("drop-{table}.sql"),
                                format!("DROP {keyword} {qualified};"),
                            )),
                    )
                })
            }
        };

        h_flex()
            .w_full()
            .flex_none()
            .px_4()
            .py_3()
            .gap_3()
            .items_start()
            .border_b_1()
            .border_color(colors.border_variant)
            .bg(colors.surface)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(38.))
                    .rounded_lg()
                    .bg(colors.accent_muted)
                    .child(
                        Icon::new(IconName::Table2)
                            .size(IconSize::Medium)
                            .color(Color::Accent),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_x_2()
                            .gap_y_1()
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .child(
                                        Label::new(format!("{}.", structure.schema))
                                            .size(LabelSize::Large)
                                            .color(Color::Muted),
                                    )
                                    .child(
                                        Label::new(structure.name.to_string())
                                            .size(LabelSize::Large)
                                            .semibold(),
                                    ),
                            )
                            .child(Tag::new(structure.kind.label()).color(Color::Accent))
                            .child(Tag::new(self.connection_name(cx)).color(Color::Muted)),
                    )
                    .when(loaded, |this| {
                        this.child(
                            h_flex()
                                .gap_3()
                                .flex_wrap()
                                .child(meta(IconName::User, format!("owner {}", structure.owner)))
                                .child(meta(
                                    IconName::Hash,
                                    format!("~{} rows", thousands(structure.stats.rows_estimate)),
                                ))
                                .child(meta(
                                    IconName::HardDrive,
                                    format!("{} total", structure.stats.total_size),
                                )),
                        )
                    })
                    .when_some(comment, |this, comment| {
                        this.child(
                            Label::new(comment.to_string())
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .child(
                        Button::new("structure-open-data", "Open data")
                            .icon(IconName::Table)
                            .style(ButtonStyle::Filled)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let table = table.clone();
                                move |_, window, cx| {
                                    window.dispatch_action(
                                        OpenTable {
                                            connection,
                                            name: table.clone(),
                                            kind,
                                        }
                                        .boxed_clone(),
                                        cx,
                                    )
                                }
                            }),
                    )
                    .child(refresh)
                    .child(
                        IconButton::new("structure-more", IconName::Ellipsis)
                            .size(ButtonSize::Compact)
                            .tooltip("More actions")
                            .on_click(more_menu),
                    ),
            )
    }
}
