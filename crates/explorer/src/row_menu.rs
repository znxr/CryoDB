use actions::workspace::{EditConnection, OpenSql, OpenStructure, OpenTable};
use domain::{
    ConnectionId, ConnectionStatus, Environment, NotificationLevel, ObjectKind, QueryLanguage,
    fixtures,
};
use gpui::Action;
use ui::{ContextMenu, ContextMenuItem, prelude::*};

use crate::ops::{self, notice};

const ENVIRONMENTS: [Environment; 4] = [
    Environment::Production,
    Environment::Staging,
    Environment::Development,
    Environment::Local,
];

#[derive(Clone)]
pub(crate) struct RowTarget {
    pub connection: ConnectionId,
    pub name: SharedString,
    pub kind: Option<ObjectKind>,
    pub language: QueryLanguage,
    pub environment: Environment,
    pub status: ConnectionStatus,
    pub parent: Option<SharedString>,
}

fn copy_name(name: SharedString) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| ops::copy_text(name.clone(), cx)
}

fn open_sql(connection: ConnectionId, title: String, sql: String) -> Box<dyn Action> {
    OpenSql {
        connection: Some(connection),
        title: SharedString::from(title),
        sql: SharedString::from(sql),
    }
    .boxed_clone()
}

pub(crate) fn row_menu(menu: ContextMenu, target: &RowTarget) -> ContextMenu {
    let menu = menu.header(target.name.clone());
    match target.kind {
        None => connection_menu(menu, target),
        Some(ObjectKind::Database | ObjectKind::Schema | ObjectKind::Group) => {
            container_menu(menu, target)
        }
        Some(kind) if kind.is_queryable() => table_menu(menu, target, kind),
        Some(ObjectKind::Column | ObjectKind::PrimaryKey | ObjectKind::Index) => {
            column_menu(menu, target)
        }
        Some(kind) => routine_menu(menu, target, kind),
    }
}

fn connection_menu(menu: ContextMenu, target: &RowTarget) -> ContextMenu {
    let id = target.connection;
    let name = target.name.clone();
    let menu = menu.action(
        "New query",
        Some(IconName::FilePlus),
        open_sql(id, "untitled.sql".into(), String::new()),
    );
    let menu = match target.status {
        ConnectionStatus::Connected => {
            menu.entry("Disconnect", Some(IconName::Unplug), move |_, cx| {
                ops::disconnect(id, cx)
            })
        }
        ConnectionStatus::Connecting => menu.item(
            ContextMenuItem::new("Connecting…")
                .icon(IconName::Loader)
                .disabled(true),
        ),
        ConnectionStatus::Disconnected | ConnectionStatus::Failed => {
            menu.entry("Connect", Some(IconName::Plug), move |_, cx| {
                ops::connect(id, cx)
            })
        }
    };
    let menu = menu
        .entry(
            "Refresh",
            Some(IconName::Refresh),
            notice(
                NotificationLevel::Success,
                "Catalog refreshed",
                format!("{name} schema metadata is up to date."),
            ),
        )
        .separator()
        .action(
            "Edit connection…",
            Some(IconName::Pencil),
            EditConnection { connection: id }.boxed_clone(),
        )
        .entry("Duplicate", Some(IconName::Copy), move |_, cx| {
            ops::duplicate(id, cx)
        })
        .entry("Copy connection URL", Some(IconName::Link), move |_, cx| {
            ops::copy_url(id, cx)
        })
        .separator();
    let current = target.environment;
    let menu = menu.submenu("Environment", Some(IconName::Tag), move |menu, _, _| {
        ENVIRONMENTS.into_iter().fold(menu, |menu, environment| {
            menu.item(
                ContextMenuItem::new(environment.label())
                    .checked(environment == current)
                    .on_click(move |_, cx| {
                        if environment != current {
                            ops::set_environment(id, environment, cx)
                        }
                    }),
            )
        })
    });
    menu.separator().item(
        ContextMenuItem::new("Remove connection")
            .icon(IconName::Trash)
            .danger()
            .on_click(move |_, cx| ops::remove(id, cx)),
    )
}

fn container_menu(menu: ContextMenu, target: &RowTarget) -> ContextMenu {
    let name = target.name.clone();
    menu.action(
        "New query here",
        Some(IconName::FilePlus),
        open_sql(
            target.connection,
            format!("{name}.sql"),
            format!("-- {name}\n"),
        ),
    )
    .entry(
        "Refresh",
        Some(IconName::Refresh),
        notice(
            NotificationLevel::Success,
            "Catalog refreshed",
            format!("{name} was reloaded."),
        ),
    )
    .entry(
        "Create table…",
        Some(IconName::Plus),
        notice(
            NotificationLevel::Info,
            "Create table",
            format!("The table designer for {name} is not available in this preview."),
        ),
    )
    .separator()
    .entry("Copy name", Some(IconName::Copy), copy_name(name))
}

fn destructive(label: &'static str, verb: &'static str, target: &RowTarget) -> ContextMenuItem {
    let name = target.name.clone();
    let production = target.environment == Environment::Production;
    ContextMenuItem::new(label)
        .icon(IconName::Trash)
        .danger()
        .on_click(move |_, cx| {
            if production {
                session::notify(
                    cx,
                    NotificationLevel::Error,
                    "Blocked: production is read-only",
                    format!("{verb} {name} was refused on a PROD connection."),
                );
            } else {
                session::notify(
                    cx,
                    NotificationLevel::Warning,
                    format!("{verb} simulated"),
                    format!("{verb} {name} would run here. Nothing was changed in this preview."),
                );
            }
        })
}

fn table_menu(menu: ContextMenu, target: &RowTarget, kind: ObjectKind) -> ContextMenu {
    let connection = target.connection;
    let name = target.name.clone();
    let select = fixtures::select_all(&name, target.language);
    menu.action(
        "Open data",
        Some(IconName::Table),
        OpenTable {
            connection,
            name: name.clone(),
            kind,
        }
        .boxed_clone(),
    )
    .action(
        "View structure",
        Some(IconName::Table2),
        OpenStructure {
            connection,
            name: name.clone(),
        }
        .boxed_clone(),
    )
    .action(
        "Query in new tab",
        Some(IconName::FilePlus),
        open_sql(connection, format!("{name}.sql"), select.clone()),
    )
    .separator()
    .entry("Copy name", Some(IconName::Copy), copy_name(name.clone()))
    .entry(
        "Copy SELECT statement",
        Some(IconName::Code),
        copy_name(SharedString::from(select)),
    )
    .entry(
        "Export…",
        Some(IconName::Download),
        notice(
            NotificationLevel::Info,
            "Export queued",
            format!("{name} will be exported as CSV once drivers are wired up."),
        ),
    )
    .separator()
    .item(destructive("Truncate…", "Truncate", target))
    .item(destructive("Drop…", "Drop", target))
}

fn column_menu(menu: ContextMenu, target: &RowTarget) -> ContextMenu {
    let name = target.name.clone();
    let menu = menu.entry("Copy name", Some(IconName::Copy), copy_name(name.clone()));
    let Some(table) = target.parent.clone() else {
        return menu;
    };
    let sql = match target.language {
        QueryLanguage::MongoQuery => format!("db.{table}.find({{ {name}: \"\" }}).limit(500)"),
        QueryLanguage::RedisCommands => format!("SCAN 0 MATCH {table}:* COUNT 500"),
        QueryLanguage::Sql | QueryLanguage::Cql => {
            format!("SELECT *\nFROM {table}\nWHERE {name} = ''\nLIMIT 500;")
        }
    };
    menu.action(
        "Filter rows by…",
        Some(IconName::ListFilter),
        open_sql(target.connection, format!("{table}.sql"), sql),
    )
    .action(
        "View in structure",
        Some(IconName::Table2),
        OpenStructure {
            connection: target.connection,
            name: table,
        }
        .boxed_clone(),
    )
}

fn routine_menu(menu: ContextMenu, target: &RowTarget, kind: ObjectKind) -> ContextMenu {
    let name = target.name.clone();
    let definition = match kind {
        ObjectKind::Sequence => format!(
            "CREATE SEQUENCE {name}\n    START WITH 1\n    INCREMENT BY 1\n    NO MAXVALUE\n    CACHE 1;"
        ),
        _ => format!(
            "CREATE OR REPLACE FUNCTION {name}()\nRETURNS trigger\nLANGUAGE plpgsql\nAS $$\nBEGIN\n    NEW.updated_at := now();\n    RETURN NEW;\nEND;\n$$;"
        ),
    };
    menu.action(
        "Open definition",
        Some(IconName::Code),
        open_sql(target.connection, format!("{name}.sql"), definition),
    )
    .separator()
    .entry("Copy name", Some(IconName::Copy), copy_name(name))
}
