use actions::workspace::{
    BackupDatabase, CompareSchemas, CompareTable, EditConnection, GenerateData, ImportData,
    ManageRoles, OpenDiagram, OpenSql, OpenStructure, OpenStructureAt, OpenTable,
    SemanticSearchDatabase, ServerActivity, StructureFocus, TransferData,
};
use domain::{ConnectionId, ConnectionStatus, DriverKind, Environment, ObjectKind, QueryLanguage};
use gpui::{Action, WeakEntity};
use session::{ENVIRONMENTS, Session, environment_name};
use ui::{ContextMenu, ContextMenuItem, prelude::*};

use crate::{Explorer, ops};

#[derive(Clone)]
pub(crate) struct RowTarget {
    pub connection: ConnectionId,
    pub name: SharedString,
    pub kind: Option<ObjectKind>,
    pub driver: DriverKind,
    pub environment: Environment,
    pub status: ConnectionStatus,
    pub parent: Option<SharedString>,
}

impl RowTarget {
    fn language(&self) -> QueryLanguage {
        self.driver.info().language
    }
}

fn copy(text: impl Into<String>) -> impl Fn(&mut Window, &mut App) + 'static {
    let text = text.into();
    move |_, cx| ops::copy_text(text.clone(), cx)
}

fn refresh(explorer: WeakEntity<Explorer>) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| {
        explorer.update(cx, |this, cx| this.refresh(cx)).ok();
    }
}

fn open_sql(connection: ConnectionId, title: String, sql: String) -> Box<dyn Action> {
    OpenSql {
        connection: Some(connection),
        title: SharedString::from(title),
        sql: SharedString::from(sql),
    }
    .boxed_clone()
}

pub(crate) fn row_menu(
    menu: ContextMenu,
    target: &RowTarget,
    explorer: WeakEntity<Explorer>,
    cx: &App,
) -> ContextMenu {
    let menu = menu.header(target.name.clone());
    match target.kind {
        None => connection_menu(menu, target, explorer),
        Some(ObjectKind::Database | ObjectKind::Schema | ObjectKind::Group) => {
            container_menu(menu, target, explorer)
        }
        Some(kind) if kind.is_queryable() => table_menu(menu, target, kind, cx),
        Some(ObjectKind::Column | ObjectKind::PrimaryKey | ObjectKind::Index) => {
            column_menu(menu, target, cx)
        }
        Some(kind) => routine_menu(menu, target, kind),
    }
}

fn connection_menu(
    menu: ContextMenu,
    target: &RowTarget,
    explorer: WeakEntity<Explorer>,
) -> ContextMenu {
    let id = target.connection;
    let menu = menu.action(
        t("New query"),
        Some(IconName::FilePlus),
        open_sql(id, "untitled.sql".into(), String::new()),
    );
    let menu = match target.status {
        ConnectionStatus::Connected => {
            menu.entry(t("Disconnect"), Some(IconName::Unplug), move |_, cx| {
                ops::disconnect(id, cx)
            })
        }
        ConnectionStatus::Connecting => menu.entry(
            t("Cancel connecting"),
            Some(IconName::Close),
            move |_, cx| ops::cancel_connect(id, cx),
        ),
        ConnectionStatus::Disconnected | ConnectionStatus::Failed => menu
            .entry(t("Connect"), Some(IconName::Plug), move |_, cx| {
                ops::connect(id, None, cx)
            })
            .entry(
                t("Connect read-only"),
                Some(IconName::Lock),
                move |_, cx| ops::connect(id, Some(true), cx),
            ),
    };
    let current = target.environment;
    let sql = target.driver.full_sql();
    let menu = menu.entry(t("Refresh"), Some(IconName::Refresh), refresh(explorer));
    let menu = if sql {
        menu.action(
            t("Transfer data…"),
            Some(IconName::ArrowLeftRight),
            TransferData {
                connection: Some(id),
                table: None,
            }
            .boxed_clone(),
        )
        .action(
            t("Import data from a file…"),
            Some(IconName::Upload),
            ImportData {
                connection: Some(id),
                table: None,
            }
            .boxed_clone(),
        )
        .action(
            t("Compare schema with…"),
            Some(IconName::GitCompare),
            CompareSchemas {
                connection: Some(id),
            }
            .boxed_clone(),
        )
    } else {
        menu
    };
    let menu = if sql {
        menu.action(
            t("Schema diagram"),
            Some(IconName::Workflow),
            OpenDiagram {
                connection: id,
                schema: None,
            }
            .boxed_clone(),
        )
    } else {
        menu
    };
    let menu = if session::vectors::supports_vector_search(target.driver) {
        menu.action(
            t("Semantic search…"),
            Some(IconName::Sparkles),
            SemanticSearchDatabase { connection: id }.boxed_clone(),
        )
    } else {
        menu
    };
    let menu = if target.driver == DriverKind::Sqlite
        || !session::db::tools::dump_tools(target.driver).is_empty()
    {
        menu.action(
            t("Back up or restore…"),
            Some(IconName::HardDrive),
            BackupDatabase {
                connection: Some(id),
            }
            .boxed_clone(),
        )
    } else {
        menu
    };
    let menu = if session::activity::supports_activity(target.driver) {
        menu.action(
            t("Server activity…"),
            Some(IconName::Activity),
            ServerActivity {
                connection: Some(id),
            }
            .boxed_clone(),
        )
    } else {
        menu
    };
    let menu = if target.driver == DriverKind::Postgres {
        menu.action(
            t("Manage roles…"),
            Some(IconName::Users),
            ManageRoles { connection: id }.boxed_clone(),
        )
    } else {
        menu
    };
    menu.separator()
        .action(
            t("Edit connection…"),
            Some(IconName::Pencil),
            EditConnection { connection: id }.boxed_clone(),
        )
        .entry(t("Duplicate"), Some(IconName::Copy), move |_, cx| {
            ops::duplicate(id, cx)
        })
        .entry(
            t("Copy connection URL"),
            Some(IconName::Link),
            move |_, cx| ops::copy_url(id, cx),
        )
        .submenu(t("Environment"), Some(IconName::Tag), move |menu, _, _| {
            ENVIRONMENTS.into_iter().fold(menu, |menu, environment| {
                menu.item(
                    ContextMenuItem::new(environment_name(environment))
                        .checked(environment == current)
                        .on_click(move |_, cx| {
                            if environment != current {
                                ops::set_environment(id, environment, cx)
                            }
                        }),
                )
            })
        })
        .separator()
        .item(
            ContextMenuItem::new(t("Remove connection"))
                .icon(IconName::Trash)
                .danger()
                .on_click(move |_, cx| ops::remove(id, cx)),
        )
}

fn create_sql(target: &RowTarget, kind: ObjectKind) -> Option<(&'static str, String)> {
    let name = &target.name;
    match (target.language(), kind) {
        (_, ObjectKind::Group) | (QueryLanguage::RedisCommands, _) => None,
        (QueryLanguage::MongoQuery, _) => Some((
            t("Create collection…"),
            "db.createCollection(\"new_collection\")".to_string(),
        )),
        (QueryLanguage::Sql | QueryLanguage::Cql, ObjectKind::Schema) => Some((
            t("Create table…"),
            format!(
                "CREATE TABLE {}.new_table (\n    id bigint PRIMARY KEY\n);",
                session::sql_text::quote_ident(target.driver, name)
            ),
        )),
        (QueryLanguage::Sql | QueryLanguage::Cql, _) => Some((
            t("Create table…"),
            "CREATE TABLE new_table (\n    id bigint PRIMARY KEY\n);".to_string(),
        )),
    }
}

fn container_menu(
    menu: ContextMenu,
    target: &RowTarget,
    explorer: WeakEntity<Explorer>,
) -> ContextMenu {
    let name = target.name.clone();
    let connection = target.connection;
    let create = target
        .kind
        .and_then(|kind| create_sql(target, kind))
        .map(|(label, sql)| {
            ContextMenuItem::new(label)
                .icon(IconName::Plus)
                .action(open_sql(connection, "new_table.sql".into(), sql))
        });
    let menu = menu
        .action(
            t("New query here"),
            Some(IconName::FilePlus),
            open_sql(
                connection,
                format!("{name}.sql"),
                format!(
                    "-- {}\n",
                    name.chars()
                        .map(|ch| if ch.is_control() { ' ' } else { ch })
                        .collect::<String>()
                ),
            ),
        )
        .entry(t("Refresh"), Some(IconName::Refresh), refresh(explorer));
    let menu = match create {
        Some(create) => menu.item(create),
        None => menu,
    };
    let diagram = target.driver.full_sql()
        && matches!(target.kind, Some(ObjectKind::Schema | ObjectKind::Database));
    let menu = if diagram {
        menu.action(
            t("Schema diagram"),
            Some(IconName::Workflow),
            OpenDiagram {
                connection,
                schema: Some(name.clone()),
            }
            .boxed_clone(),
        )
    } else {
        menu
    };
    menu.separator()
        .entry(t("Copy name"), Some(IconName::Copy), copy(name))
}

fn sql_name(target: &RowTarget, name: &str, cx: &App) -> String {
    let (schema, table) = match name.split_once('.') {
        Some((schema, table)) => (schema.to_string(), table.to_string()),
        None => (
            Session::global(cx)
                .read(cx)
                .relation_schema(target.connection, name)
                .unwrap_or_default(),
            name.to_string(),
        ),
    };
    session::sql_text::qualified_ident(target.driver, &schema, &table)
}

fn destructive_sql(target: &RowTarget, kind: ObjectKind, truncate: bool, cx: &App) -> String {
    let name = &target.name;
    if target.driver == DriverKind::Elasticsearch {
        let plain = name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'));
        return match (plain, truncate) {
            (false, _) => String::new(),
            (true, true) => {
                format!("POST /{name}/_delete_by_query {{\"query\": {{\"match_all\": {{}}}}}}")
            }
            (true, false) => format!("DELETE /{name}"),
        };
    }
    match target.language() {
        QueryLanguage::MongoQuery if truncate => {
            format!("db.getCollection({:?}).deleteMany({{}})", name.as_ref())
        }
        QueryLanguage::MongoQuery => format!("db.getCollection({:?}).drop()", name.as_ref()),
        QueryLanguage::RedisCommands => {
            format!("UNLINK {}", session::sql_text::redis_quote(name))
        }
        QueryLanguage::Sql | QueryLanguage::Cql if truncate => {
            format!("TRUNCATE TABLE {};", sql_name(target, name, cx))
        }
        QueryLanguage::Sql | QueryLanguage::Cql => {
            let object = match kind {
                ObjectKind::View => "VIEW",
                ObjectKind::MaterializedView => "MATERIALIZED VIEW",
                _ => "TABLE",
            };
            format!("DROP {object} {};", sql_name(target, name, cx))
        }
    }
}

fn destructive(
    label: &'static str,
    target: &RowTarget,
    kind: ObjectKind,
    truncate: bool,
    cx: &App,
) -> ContextMenuItem {
    let item = ContextMenuItem::new(label).icon(IconName::Trash).danger();
    if target.environment == Environment::Production {
        return item.disabled(true).detail(t("Production"));
    }
    item.action(open_sql(
        target.connection,
        format!("{}.sql", target.name),
        destructive_sql(target, kind, truncate, cx),
    ))
}

fn table_menu(menu: ContextMenu, target: &RowTarget, kind: ObjectKind, cx: &App) -> ContextMenu {
    let connection = target.connection;
    let name = target.name.clone();
    let select = Session::global(cx)
        .read(cx)
        .select_rows_sql(connection, &name);
    let truncatable = matches!(kind, ObjectKind::Table | ObjectKind::Collection);
    let drop_label = if target.language() == QueryLanguage::RedisCommands {
        t("Delete…")
    } else {
        t("Drop…")
    };
    let menu = menu
        .action(
            t("Open data"),
            Some(IconName::Table),
            OpenTable {
                connection,
                name: name.clone(),
                kind,
            }
            .boxed_clone(),
        )
        .action(
            t("View structure"),
            Some(IconName::Table2),
            OpenStructure {
                connection,
                name: name.clone(),
            }
            .boxed_clone(),
        )
        .action(
            t("View DDL"),
            Some(IconName::FileCode),
            OpenStructureAt {
                connection,
                name: name.clone(),
                focus: StructureFocus::Ddl,
            }
            .boxed_clone(),
        )
        .action(
            t("Query in new tab"),
            Some(IconName::FilePlus),
            open_sql(connection, format!("{name}.sql"), select.clone()),
        )
        .action(
            t("Compare with…"),
            Some(IconName::GitCompare),
            CompareTable {
                connection,
                name: name.clone(),
            }
            .boxed_clone(),
        )
        .action(
            t("Copy to another connection…"),
            Some(IconName::ArrowLeftRight),
            TransferData {
                connection: Some(connection),
                table: Some(name.clone()),
            }
            .boxed_clone(),
        );
    let menu = if kind == ObjectKind::Table && target.driver.full_sql() {
        [10usize, 100, 1_000]
            .into_iter()
            .fold(menu, |menu, rows| {
                menu.action(
                    tf("Generate {} test rows…", &[&rows]),
                    Some(IconName::Sparkles),
                    GenerateData {
                        connection,
                        table: name.clone(),
                        rows,
                    }
                    .boxed_clone(),
                )
            })
            .action(
                t("Import data from a file…"),
                Some(IconName::Upload),
                ImportData {
                    connection: Some(connection),
                    table: Some(name.clone()),
                }
                .boxed_clone(),
            )
    } else {
        menu
    };
    let menu = menu
        .separator()
        .entry(t("Copy name"), Some(IconName::Copy), copy(name))
        .entry(
            t("Copy SELECT statement"),
            Some(IconName::Code),
            copy(select),
        )
        .separator();
    let menu = if truncatable {
        menu.item(destructive(t("Truncate…"), target, kind, true, cx))
    } else {
        menu
    };
    menu.item(destructive(drop_label, target, kind, false, cx))
}

fn column_menu(menu: ContextMenu, target: &RowTarget, cx: &App) -> ContextMenu {
    let name = target.name.clone();
    let menu = menu.entry(t("Copy name"), Some(IconName::Copy), copy(name.clone()));
    let Some(table) = target.parent.clone() else {
        return menu;
    };
    let sql = match target.language() {
        QueryLanguage::MongoQuery => format!(
            "db.getCollection({:?}).find({{ {:?}: \"\" }}).limit(500)",
            table.as_ref(),
            name.as_ref()
        ),
        QueryLanguage::RedisCommands => format!(
            "SCAN 0 MATCH {} COUNT 500",
            session::sql_text::redis_quote(&format!("{table}:*"))
        ),
        QueryLanguage::Sql | QueryLanguage::Cql => {
            format!(
                "SELECT *\nFROM {}\nWHERE {} = ''\nLIMIT 500;",
                sql_name(target, &table, cx),
                session::sql_text::quote_ident(target.driver, &name)
            )
        }
    };
    let menu = menu
        .action(
            t("Filter rows by…"),
            Some(IconName::ListFilter),
            open_sql(target.connection, format!("{table}.sql"), sql),
        )
        .action(
            t("View structure"),
            Some(IconName::Table2),
            OpenStructureAt {
                connection: target.connection,
                name: table.clone(),
                focus: StructureFocus::Column(name.clone()),
            }
            .boxed_clone(),
        );
    if target.language() != QueryLanguage::Sql {
        return menu;
    }
    menu.action(
        t("Alter column…"),
        Some(IconName::Settings),
        OpenStructureAt {
            connection: target.connection,
            name: table,
            focus: StructureFocus::AlterColumn(name),
        }
        .boxed_clone(),
    )
}

fn definition_sql(driver: DriverKind, kind: ObjectKind, name: &str) -> Option<String> {
    use session::{sql_text::quote_ident, string_literal};
    let object = if kind == ObjectKind::Sequence {
        "SEQUENCE"
    } else {
        "FUNCTION"
    };
    let literal = string_literal(driver, name);
    let quoted = quote_ident(driver, name);
    Some(match driver {
        DriverKind::Postgres if kind == ObjectKind::Sequence => {
            format!("SELECT * FROM pg_sequences WHERE sequencename = {literal};")
        }
        DriverKind::Postgres => format!(
            "SELECT pg_get_functiondef({}::regproc);",
            string_literal(driver, &quoted)
        ),
        DriverKind::CockroachDb | DriverKind::MySql | DriverKind::MariaDb => {
            format!("SHOW CREATE {object} {quoted};")
        }
        DriverKind::SqlServer if kind == ObjectKind::Sequence => {
            format!("SELECT * FROM sys.sequences WHERE name = {literal};")
        }
        DriverKind::SqlServer => format!("EXEC sp_helptext {literal};"),
        DriverKind::Oracle => {
            format!("SELECT DBMS_METADATA.GET_DDL('{object}', {literal}) FROM dual;")
        }
        _ => return None,
    })
}

fn routine_menu(menu: ContextMenu, target: &RowTarget, kind: ObjectKind) -> ContextMenu {
    let name = target.name.clone();
    let menu = match definition_sql(target.driver, kind, &name) {
        Some(sql) => menu
            .action(
                t("Show definition"),
                Some(IconName::Code),
                open_sql(target.connection, format!("{name}.sql"), sql),
            )
            .separator(),
        None => menu,
    };
    menu.entry(t("Copy name"), Some(IconName::Copy), copy(name))
}
