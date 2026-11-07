use actions::{
    query::{
        CancelQuery, CommitTransaction, ExplainQuery, FormatQuery, RollbackTransaction, RunAll,
        RunQuery, SaveQuery, ToggleResults,
    },
    workspace::{
        InsertSql, NewQuery, OpenReferencedRow, OpenRelated, OpenSql, OpenTable,
        SemanticSearchDatabase,
    },
};
use std::time::Duration;

use domain::{ConnectionId, DocumentKind, NotificationLevel, ObjectKind, QueryLanguage};
use gpui::{App, Task};
use session::OpenTab;
use ui::prelude::*;
use workspace::Workspace;

use crate::{QueryItem, sql::extension};

const FALLBACK_CONNECTION: ConnectionId = ConnectionId(1);
const TAB_SAVE_DELAY: Duration = Duration::from_millis(500);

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

pub fn open_default_documents(
    workspace: &mut Workspace,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let session = workspace.session().read(cx);
    let tabs = session.saved_tabs();
    let active = session.saved_active_tab();
    let fallback = workspace
        .active_connection_id(cx)
        .unwrap_or(FALLBACK_CONNECTION);
    if tabs.is_empty() {
        new_query(workspace, window, cx);
    } else {
        let mut ids = Vec::with_capacity(tabs.len());
        for tab in tabs {
            let connection = tab.connection.unwrap_or(fallback);
            let item = cx.new(|cx| {
                let mut item = QueryItem::new(
                    DocumentKind::Query,
                    tab.title.clone(),
                    connection,
                    tab.sql.clone(),
                    None,
                    false,
                    cx,
                );
                item.restore(&tab);
                item
            });
            ids.push((item.entity_id(), tab.pinned));
            workspace.add_item(item, window, cx);
        }
        for (id, pinned) in &ids {
            if *pinned {
                workspace.set_pinned(*id, true, cx);
            }
        }
        if let Some((id, _)) = ids.get(active.unwrap_or(0)).or(ids.first()) {
            workspace.activate_item_by_id(*id, window, cx);
        }
    }
    persist_tabs(cx);
}

fn open_tabs(workspace: &Workspace, cx: &App) -> TabSnapshot {
    let active = workspace.active_item().map(|item| item.item_id());
    let mut tabs = Vec::new();
    let mut active_tab = None;
    for item in workspace.items_of_type::<QueryItem>() {
        if Some(item.entity_id()) == active {
            active_tab = Some(tabs.len());
        }
        let mut tab = item.read(cx).open_tab(cx);
        tab.pinned = workspace.is_pinned(item.entity_id());
        tabs.push(tab);
    }
    (tabs, active_tab)
}

type TabSnapshot = (Vec<OpenTab>, Option<usize>);

#[derive(Default)]
struct TabSaver {
    scheduled: Option<TabSnapshot>,
    _pending: Option<Task<()>>,
}

impl TabSaver {
    fn schedule(&mut self, snapshot: TabSnapshot, cx: &mut Context<Workspace>) {
        if self.scheduled.as_ref() == Some(&snapshot) {
            return;
        }
        self.scheduled = Some(snapshot);
        self._pending = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(TAB_SAVE_DELAY).await;
            workspace
                .update(cx, |workspace, cx| {
                    let (tabs, active) = open_tabs(workspace, cx);
                    workspace
                        .session()
                        .update(cx, |session, _| session.save_tabs(&tabs, active));
                })
                .ok();
        }));
    }
}

fn persist_tabs(cx: &mut Context<Workspace>) {
    let mut saver = TabSaver::default();
    cx.observe_self(move |workspace, cx| {
        let snapshot = open_tabs(workspace, cx);
        saver.schedule(snapshot, cx);
    })
    .detach();
}
