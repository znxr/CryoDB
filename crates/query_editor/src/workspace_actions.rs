use actions::{
    query::{
        CancelQuery, ChartResults, CommitTransaction, ExplainQuery, FormatQuery,
        RollbackTransaction, RunAll, RunQuery, SaveQuery, ToggleResults,
    },
    workspace::{
        InsertSql, NewQuery, OpenReferencedRow, OpenRelated, OpenSql, OpenTable,
        SemanticSearchDatabase,
    },
};

use domain::{ConnectionId, DocumentKind, NotificationLevel, ObjectKind, QueryLanguage};
use gpui::App;
use ui::prelude::*;
use workspace::Workspace;

use crate::{QueryItem, sql::extension};

const FALLBACK_CONNECTION: ConnectionId = ConnectionId(1);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.on_reset(new_query);
        workspace.on_enter(replace_blank_tabs);
        workspace
            .register_action(|workspace, _: &NewQuery, window, cx| new_query(workspace, window, cx))
            .register_action(|workspace, action: &OpenTable, window, cx| {
                open_table(workspace, action, window, cx)
            })
            .register_action(|workspace, action: &OpenSql, window, cx| {
                open_sql(workspace, action, window, cx)
            })
            .register_action(|_, action: &SemanticSearchDatabase, window, cx| {
                crate::semantic::open(action.connection, window, cx)
            })
            .register_action(|workspace, action: &InsertSql, window, cx| {
                insert_sql(workspace, action, window, cx)
            })
            .register_action(|workspace, action: &OpenReferencedRow, window, cx| {
                open_referenced_row(workspace, action, window, cx)
            })
            .register_action(|workspace, action: &OpenRelated, window, cx| {
                open_related(workspace, action, window, cx)
            })
            .register_action(|workspace, _: &RunQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.run(cx))
            })
            .register_action(|workspace, _: &RunAll, _, cx| {
                with_active(workspace, cx, |item, cx| item.run_all(cx))
            })
            .register_action(|workspace, _: &CommitTransaction, _, cx| {
                with_active(workspace, cx, |item, cx| item.commit(cx))
            })
            .register_action(|workspace, _: &RollbackTransaction, _, cx| {
                with_active(workspace, cx, |item, cx| item.rollback(cx))
            })
            .register_action(|workspace, _: &ToggleResults, _, cx| {
                with_active(workspace, cx, |item, cx| item.toggle_results(cx))
            })
            .register_action(|workspace, _: &SaveQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.save(cx))
            })
            .register_action(|workspace, _: &ChartResults, _, cx| {
                with_active(workspace, cx, |item, cx| {
                    item.results_open = true;
                    item.results
                        .update(cx, |results, cx| results.show_chart(cx));
                    cx.notify();
                })
            })
            .register_action(|workspace, _: &ExplainQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.explain(cx))
            })
            .register_action(|workspace, _: &FormatQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.format(cx))
            })
            .register_action(|workspace, _: &CancelQuery, _, cx| {
                if let Some(item) = workspace.active_item_as::<QueryItem>() {
                    item.update(cx, |item, cx| item.cancel(cx));
                }
            });
    })
    .detach();
}

fn with_active(
    workspace: &mut Workspace,
    cx: &mut Context<Workspace>,
    update: impl FnOnce(&mut QueryItem, &mut Context<QueryItem>),
) {
    match workspace.active_item_as::<QueryItem>() {
        Some(item) => item.update(cx, update),
        None => session::notify(
            cx,
            NotificationLevel::Info,
            t("No query open"),
            t("Open a query tab first (Ctrl T)."),
        ),
    }
}

fn new_query(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let connection = workspace
        .active_connection_id(cx)
        .unwrap_or(FALLBACK_CONNECTION);
    let untitled = workspace
        .items_of_type::<QueryItem>()
        .filter(|item| item.read(cx).document().title.starts_with("untitled"))
        .count();
    let language = workspace
        .session()
        .read(cx)
        .connection(connection)
        .map_or(QueryLanguage::Sql, |connection| {
            connection.driver.info().language
        });
    let title = format!("untitled-{}.{}", untitled + 1, extension(language));
    let item =
        cx.new(|cx| QueryItem::new(DocumentKind::Query, title, connection, "", None, true, cx));
    workspace.add_item(item, window, cx);
}

fn open_table(
    workspace: &mut Workspace,
    action: &OpenTable,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let OpenTable {
        connection,
        name,
        kind,
    } = action.clone();
    workspace.open_or_activate(
        QueryItem::table_key(connection, &name),
        window,
        cx,
        move |_, cx| QueryItem::table(connection, name, kind, cx),
    );
}

fn open_sql(
    workspace: &mut Workspace,
    action: &OpenSql,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let connection = action
        .connection
        .or_else(|| workspace.active_connection_id(cx))
        .unwrap_or(FALLBACK_CONNECTION);
    let title = action.title.to_string();
    let sql = action.sql.to_string();
    let item = cx.new(|cx| {
        let mut item = QueryItem::new(DocumentKind::Query, title, connection, sql, None, true, cx);
        item.pristine = true;
        item
    });
    workspace.add_item(item, window, cx);
}

fn insert_sql(
    workspace: &mut Workspace,
    action: &InsertSql,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    match workspace.active_item_as::<QueryItem>() {
        Some(item) => {
            let sql = action.sql.to_string();
            item.update(cx, |item, cx| item.insert_text(&sql, cx));
            window.focus(&gpui::Focusable::focus_handle(item.read(cx), cx));
        }
        None => open_sql(
            workspace,
            &OpenSql {
                connection: action.connection,
                title: SharedString::from(t("Cryo AI query")),
                sql: action.sql.clone(),
            },
            window,
            cx,
        ),
    }
}

fn open_referenced_row(
    workspace: &mut Workspace,
    action: &OpenReferencedRow,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let connection = action.connection;
    let name = action.table.clone();
    let item = workspace.open_or_activate(
        QueryItem::table_key(connection, &name),
        window,
        cx,
        move |_, cx| QueryItem::table(connection, name, ObjectKind::Table, cx),
    );
    let filters = action.filters.clone();
    item.update(cx, |item, cx| {
        item.results
            .update(cx, |results, cx| results.filter_equal(filters, cx))
    });
}

fn open_related(
    workspace: &mut Workspace,
    action: &OpenRelated,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let title = action.title.to_string();
    let sql = action.sql.to_string();
    let connection = action.connection;
    let item = cx.new(|cx| {
        cx.spawn(async move |this, cx| {
            this.update(cx, |item: &mut QueryItem, cx| item.run_all(cx))
                .ok();
        })
        .detach();
        QueryItem::new(DocumentKind::Query, title, connection, sql, None, false, cx)
    });
    workspace.add_item(item, window, cx);
}

fn replace_blank_tabs(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
    let Some(connection) = workspace.session().read(cx).active_id() else {
        return;
    };
    let blank: Vec<_> = workspace
        .items_of_type::<QueryItem>()
        .filter(|item| {
            let item = item.read(cx);
            let doc = item.document();
            doc.kind == DocumentKind::Query
                && doc.connection != connection
                && doc.text.trim().is_empty()
                && !item.is_saved()
        })
        .map(|item| item.entity_id())
        .collect();
    if blank.is_empty() {
        return;
    }
    for id in blank {
        workspace.close_item(id, window, cx);
    }
    if workspace.items_of_type::<QueryItem>().next().is_none() {
        new_query(workspace, window, cx);
    }
}

pub fn open_default_documents(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    workspace
        .session()
        .update(cx, |session, _| session.forget_open_tabs());
    new_query(workspace, window, cx);
}
