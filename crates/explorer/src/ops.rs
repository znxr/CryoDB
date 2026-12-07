use domain::{ConnectionId, Environment, NotificationLevel};
use gpui::{App, ClipboardItem};
use session::Session;
use ui::{t, tf};

pub(crate) fn copy_text(text: impl Into<String>, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
}

pub(crate) fn cancel_connect(id: ConnectionId, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.cancel_connect(id, cx);
    });
}

pub(crate) fn connect(id: ConnectionId, read_only: Option<bool>, cx: &mut App) {
    let session = Session::global(cx);
    if session.read(cx).connection(id).is_none() {
        return;
    }
    let task = session.update(cx, |session, cx| session.connect(id, read_only, cx));
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(()) => session.update(cx, |session, cx| session.activate(id, cx)),
            Err(error) if error.is_cancelled() => {}
            Err(error) => {
                let name = session
                    .read(cx)
                    .connection(id)
                    .map(|connection| connection.name.to_string())
                    .unwrap_or_default();
                session::notify(
                    cx,
                    NotificationLevel::Error,
                    tf("Couldn't connect to {}", &[&name]),
                    error.to_string(),
                );
            }
        })
        .ok();
    })
    .detach();
}

pub(crate) fn load_demo(cx: &mut App) -> Option<ConnectionId> {
    Session::global(cx)
        .update(cx, |session, cx| session.load_demo_connections(cx))
        .first()
        .copied()
}

pub(crate) fn disconnect(id: ConnectionId, cx: &mut App) {
    Session::global(cx)
        .update(cx, |session, cx| session.disconnect(id, cx))
        .detach();
}

pub(crate) fn duplicate(id: ConnectionId, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| session.duplicate_connection(id, cx));
}

pub(crate) fn remove(id: ConnectionId, cx: &mut App) {
    let removed = Session::global(cx).update(cx, |session, cx| session.remove_connection(id, cx));
    if let Some(removed) = removed {
        session::notify(
            cx,
            NotificationLevel::Info,
            tf("Removed {}", &[&removed.name]),
            removed.endpoint.to_string(),
        );
    }
}

pub(crate) fn set_environment(id: ConnectionId, environment: Environment, cx: &mut App) {
    Session::global(cx).update(cx, |session, cx| {
        session.set_environment(id, environment, cx)
    });
}

pub(crate) fn copy_url(id: ConnectionId, cx: &mut App) {
    let url = Session::global(cx)
        .read(cx)
        .connection(id)
        .map(session::connection_url);
    if let Some(url) = url {
        copy_text(url, cx);
    }
}

pub(crate) fn import_connections(path: Option<std::path::PathBuf>, cx: &mut App) {
    let task = Session::global(cx).update(cx, |session, cx| {
        session.import_external_connections(path, cx)
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok((apps, report)) => {
                let mut body = ui::tf(
                    "{} added, {} were already here",
                    &[&report.added, &report.existing],
                );
                if !report.skipped.is_empty() {
                    body.push_str(" · ");
                    body.push_str(&ui::tf("{} could not be read", &[&report.skipped.len()]));
                }
                body.push_str(". ");
                body.push_str(t(
                    "Passwords are not imported; Cryo asks for them on first connect.",
                ));
                session::notify(
                    cx,
                    domain::NotificationLevel::Success,
                    ui::tf("Connections imported from {}", &[&apps]),
                    body,
                );
            }
            Err(error) => session::notify(
                cx,
                domain::NotificationLevel::Error,
                t("Couldn't import the connections"),
                error.to_string(),
            ),
        })
        .ok();
    })
    .detach();
}

const REFERENCE_SAMPLE: usize = 200;

async fn scalar_rows(
    connection: ConnectionId,
    sql: String,
    cx: &mut gpui::AsyncApp,
) -> Result<Vec<domain::Value>, String> {
    let run = cx
        .update(|cx| {
            Session::global(cx).update(cx, |session, cx| {
                session.execute_untracked(
                    connection,
                    sql,
                    session::db::ExecuteOptions::read_only().with_row_limit(Some(REFERENCE_SAMPLE)),
                    session::db::CancelToken::new(),
                    cx,
                )
            })
        })
        .map_err(|error| error.to_string())?;
    let outcomes = run.await.map_err(|error| error.to_string())?;
    if let Some(error) = outcomes.iter().find_map(|outcome| outcome.error()) {
        return Err(error.to_string());
    }
    Ok(outcomes
        .iter()
        .find_map(|outcome| outcome.rows())
        .map(|rows| {
            (0..domain::ResultSet::row_count(rows.as_ref()))
                .map(|row| domain::ResultSet::value(rows.as_ref(), row, 0))
                .collect()
        })
        .unwrap_or_default())
}

async fn generated_sql(
    action: &actions::workspace::GenerateData,
    cx: &mut gpui::AsyncApp,
) -> Result<String, String> {
    use session::sql_text::{qualified_ident, quote_ident};
    let connection = action.connection;
    let (driver, schema, table, structure) = cx
        .update(|cx| {
            let session = Session::global(cx);
            let (schema, table) = match action.table.split_once('.') {
                Some((schema, table)) => (schema.to_string(), table.to_string()),
                None => (
                    session
                        .read(cx)
                        .relation_schema(connection, &action.table)
                        .unwrap_or_default(),
                    action.table.to_string(),
                ),
            };
            let driver = session
                .read(cx)
                .connection(connection)
                .map(|found| found.driver);
            let structure = session.update(cx, |session, cx| {
                session.structure(connection, schema.clone(), table.clone(), cx)
            });
            (driver, schema, table, structure)
        })
        .map_err(|error| error.to_string())?;
    let driver = driver.ok_or_else(|| String::from(t("The connection was removed")))?;
    let structure = structure.await.map_err(|error| error.to_string())?;
    let source = qualified_ident(driver, &schema, &table);
    let key = structure
        .columns
        .iter()
        .find(|column| column.primary_key && !session::datagen::is_generated(column));
    let first_key = match key {
        Some(key) => {
            let sql = format!(
                "SELECT MAX({}) FROM {source}",
                quote_ident(driver, &key.name)
            );
            match scalar_rows(connection, sql, cx).await?.first() {
                Some(domain::Value::Int(max)) => max.saturating_add(1),
                Some(domain::Value::Float(max)) => (*max as i64).saturating_add(1),
                _ => 1,
            }
        }
        None => 1,
    };
    let mut references = std::collections::HashMap::new();
    for column in &structure.columns {
        let Some(target) = column.foreign_key.as_ref() else {
            continue;
        };
        let (target_schema, target_table) = match target.table.split_once('.') {
            Some((schema, table)) => (schema.to_string(), table.to_string()),
            None => (schema.clone(), target.table.to_string()),
        };
        let sql = format!(
            "SELECT DISTINCT {} FROM {}",
            quote_ident(driver, &target.column),
            qualified_ident(driver, &target_schema, &target_table)
        );
        let values: Vec<domain::Value> = scalar_rows(connection, sql, cx)
            .await?
            .into_iter()
            .filter(|value| !matches!(value, domain::Value::Null))
            .collect();
        references.insert(column.name.to_string(), values);
    }
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64);
    session::datagen::generate_sql(
        driver,
        &schema,
        &table,
        &session::datagen::GenerateSpec {
            columns: &structure.columns,
            count: action.rows,
            first_key,
            references: &references,
            seed,
        },
    )
}

pub(crate) fn generate_data(
    action: actions::workspace::GenerateData,
    window: &mut gpui::Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let result = generated_sql(&action, cx).await;
            cx.update(|window, cx| match result {
                Ok(sql) => window.dispatch_action(
                    Box::new(actions::workspace::OpenSql {
                        connection: Some(action.connection),
                        title: gpui::SharedString::from(format!("{}-test-rows.sql", action.table)),
                        sql: gpui::SharedString::from(sql),
                    }),
                    cx,
                ),
                Err(error) => session::notify(
                    cx,
                    NotificationLevel::Error,
                    t("Couldn't generate test rows"),
                    error,
                ),
            })
            .ok();
        })
        .detach();
}
