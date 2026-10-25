use actions::{
    query::{CancelQuery, ExplainQuery, FormatQuery, RunQuery, SaveQuery, ToggleResults},
    workspace::{NewQuery, OpenSql, OpenTable},
};
use domain::{ConnectionId, DocumentKind, NotificationLevel, QueryLanguage, fixtures};
use gpui::App;
use ui::prelude::*;
use workspace::Workspace;

use crate::QueryItem;

const FALLBACK_CONNECTION: ConnectionId = ConnectionId(1);

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace
            .register_action(|workspace, _: &NewQuery, window, cx| new_query(workspace, window, cx))
            .register_action(|workspace, action: &OpenTable, window, cx| {
                open_table(workspace, action, window, cx)
            })
            .register_action(|workspace, action: &OpenSql, window, cx| {
                open_sql(workspace, action, window, cx)
            })
            .register_action(|workspace, _: &RunQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.run(cx))
            })
            .register_action(|workspace, _: &ToggleResults, _, cx| {
                with_active(workspace, cx, |item, cx| item.toggle_results(cx))
            })
            .register_action(|workspace, _: &SaveQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.save(cx))
            })
            .register_action(|workspace, _: &ExplainQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.explain(cx))
            })
            .register_action(|workspace, _: &FormatQuery, _, cx| {
                with_active(workspace, cx, |item, cx| item.format(cx))
            })
            .register_action(|workspace, _: &CancelQuery, _, cx| {
                let cancelled = workspace
                    .active_item_as::<QueryItem>()
                    .is_some_and(|item| item.update(cx, |item, cx| item.cancel(cx)));
                if !cancelled {
                    session::notify(
                        cx,
                        NotificationLevel::Info,
                        "Nothing to cancel",
                        "No statement is running in this tab.",
                    );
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
            "No query open",
            "Open a query tab first (Ctrl T).",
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
    let title = format!("untitled-{}.sql", untitled + 1);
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
    let item =
        cx.new(|cx| QueryItem::new(DocumentKind::Query, title, connection, sql, None, true, cx));
    workspace.add_item(item, window, cx);
}

pub fn open_default_documents(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let documents = [
        cx.new(|cx| {
            QueryItem::new(
                DocumentKind::Query,
                "revenue_by_cohort.sql",
                ConnectionId(1),
                fixtures::COHORT_REVENUE,
                Some(fixtures::cohorts()),
                true,
                cx,
            )
        }),
        cx.new(|cx| {
            QueryItem::new(
                DocumentKind::Table,
                "users",
                ConnectionId(1),
                fixtures::select_all("public.users", QueryLanguage::Sql),
                Some(fixtures::users()),
                false,
                cx,
            )
        }),
        cx.new(|cx| {
            QueryItem::new(
                DocumentKind::Query,
                "live_events.sql",
                ConnectionId(2),
                fixtures::LIVE_EVENTS,
                Some(fixtures::events()),
                false,
                cx,
            )
        }),
    ];
    for document in documents {
        workspace.add_item(document, window, cx);
    }
    workspace.activate_item(0, window, cx);
}
