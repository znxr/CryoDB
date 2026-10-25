use actions::workspace::{OpenSql, OpenTable};
use domain::{NotificationLevel, fixtures};
use gpui::{Action, ClickEvent};
use ui::{ContextMenuItem, Tag, deploy_context_menu, prelude::*};

use crate::{
    item::TableStructureItem,
    util::{copier, notice, thousands},
};

fn meta(icon: IconName, text: impl Into<SharedString>) -> Div {
    h_flex()
        .gap_1()
        .child(Icon::new(icon).size(IconSize::XSmall).color(Color::Muted))
        .child(Label::new(text).size(LabelSize::XSmall).color(Color::Muted))
}

impl TableStructureItem {
    pub(crate) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = cx.theme().colors;
        let structure = self.structure.clone();
        let qualified = SharedString::from(self.qualified_name());
        let connection = self.connection;
        let kind = self.object_kind();
        let table = self.table.clone();
        let language = self.language(cx);
        let ddl = SharedString::from(structure.ddl.to_string());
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
                let select = fixtures::select_all(&qualified, language);
                let table = table.clone();
                let ddl = ddl.clone();
                deploy_context_menu(event.position(), window, cx, move |menu, _, _| {
                    menu.header(qualified.clone())
                        .action(
                            "Query in new tab",
                            Some(IconName::FilePlus),
                            OpenSql {
                                connection: Some(connection),
                                title: SharedString::from(format!("{table}.sql")),
                                sql: SharedString::from(select.clone()),
                            }
                            .boxed_clone(),
                        )
                        .entry(
                            "Copy qualified name",
                            Some(IconName::Copy),
                            copier(qualified.clone(), "Name"),
                        )
                        .entry("Copy DDL", Some(IconName::Code), copier(ddl.clone(), "DDL"))
                        .entry(
                            "Export schema…",
                            Some(IconName::Download),
                            notice(
                                NotificationLevel::Success,
                                "Schema exported",
                                format!("{qualified} written to ~/Downloads/{table}.schema.sql"),
                            ),
                        )
                        .entry(
                            "Generate ER diagram",
                            Some(IconName::Workflow),
                            notice(
                                NotificationLevel::Info,
                                "ER diagram queued",
                                format!("Diagram for {qualified} will open when ready."),
                            ),
                        )
                        .separator()
                        .item(
                            ContextMenuItem::new("Truncate table…")
                                .icon(IconName::Minus)
                                .danger()
                                .on_click(notice(
                                    NotificationLevel::Warning,
                                    "Truncate blocked",
                                    format!("TRUNCATE {qualified} is disabled in this preview."),
                                )),
                        )
                        .item(
                            ContextMenuItem::new("Drop table…")
                                .icon(IconName::Trash)
                                .danger()
                                .on_click(notice(
                                    NotificationLevel::Error,
                                    "Drop blocked",
                                    format!("DROP TABLE {qualified} requires elevated privileges."),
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
                            .child(
                                Tag::new(self.connection_name(cx)).color(Color::Muted),
                            ),
                    )
                    .child(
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
                    .child(match comment {
                        Some(comment) => Label::new(comment.to_string())
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                        None => Label::new("No comment")
                            .size(LabelSize::Small)
                            .color(Color::Placeholder)
                            .italic(),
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
                        Button::new("structure-edit", "Edit table…")
                            .icon(IconName::Pencil)
                            .size(ButtonSize::Compact)
                            .on_click({
                                let qualified = qualified.clone();
                                move |_, _, cx| {
                                    session::notify(
                                        cx,
                                        NotificationLevel::Info,
                                        "Table editor",
                                        format!(
                                            "Visual editing of {qualified} is coming soon; use the DDL tab meanwhile."
                                        ),
                                    )
                                }
                            }),
                    )
                    .child(
                        IconButton::new("structure-more", IconName::Ellipsis)
                            .size(ButtonSize::Compact)
                            .tooltip("More actions")
                            .on_click(more_menu),
                    ),
            )
    }
}
