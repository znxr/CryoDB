use std::sync::Arc;

use actions::{
    assistant::ToggleAssistantFullscreen,
    workspace::{
        BackupDatabase, CompareSchemas, EditConnection, ImportData, ManageRoles, NewConnection,
        ServerActivity, TransferData,
    },
};
use ai::ToolSpec;
use domain::{DriverKind, SavedQuery};
use gpui::{Action, AppContext, AsyncApp, SharedString};
use serde_json::{Value as Json, json};
use session::{HistoryStore, SavedQueryStore};
use ui::t;

use crate::{
    dbtools::{ToolEnv, ToolRun, closed, resolve},
    tools::{OPEN_TOOL, SAVE_QUERY, SEARCH_HISTORY},
};

const HISTORY_DEFAULT: usize = 10;
const HISTORY_MAX: usize = 30;
const STATEMENT_CHARS: usize = 600;
const NAME_CHARS: usize = 80;

pub(crate) const APP_TOOLS: [&str; 8] = [
    "transfer",
    "import_data",
    "compare_schemas",
    "backup",
    "server_activity",
    "roles",
    "new_connection",
    "edit_connection",
];

pub(crate) fn open_tool_spec() -> ToolSpec {
    ToolSpec::new(
        OPEN_TOOL,
        "Open one of Cryo's own tools in a tab for the user to finish there: transfer (copy tables between connections, export or run .sql files), import_data (CSV, JSON or Excel into a table), compare_schemas (differences and migration script), backup (back up or restore), server_activity (sessions, locks, kill), roles (PostgreSQL users and permissions), new_connection, edit_connection. Use it instead of explaining menus. You never see or handle passwords.",
        json!({
            "type": "object",
            "properties": {
                "tool": {"type": "string", "enum": APP_TOOLS},
                "connection": {"type": "string", "description": "Connection id from list_connections. Omit for the active connection."},
                "table": {"type": "string", "description": "Table to preselect, for transfer and import_data."}
            },
            "required": ["tool"],
            "additionalProperties": false,
        }),
    )
}

pub(crate) fn save_query_spec() -> ToolSpec {
    ToolSpec::new(
        SAVE_QUERY,
        "Save a query in the user's Saved queries so they can reopen it later. Use it only when the user asks to save or keep a query.",
        json!({
            "type": "object",
            "properties": {
                "name": {"type": "string", "description": "Short name, at most six words."},
                "sql": {"type": "string", "description": "The full statement to save."},
                "folder": {"type": "string", "description": "Folder name. Omit for the default folder."},
                "description": {"type": "string", "description": "One sentence on what it answers."}
            },
            "required": ["name", "sql"],
            "additionalProperties": false,
        }),
    )
}

pub(crate) fn search_history_spec() -> ToolSpec {
    ToolSpec::new(
        SEARCH_HISTORY,
        "Search the statements the user ran before in Cryo, newest first. Use it when they refer to a query they ran earlier.",
        json!({
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "Words that must appear in the statement. Omit for the most recent ones."},
                "connection": {"type": "string", "description": "Connection id to limit the search to."},
                "limit": {"type": "integer", "minimum": 1, "maximum": HISTORY_MAX, "default": HISTORY_DEFAULT}
            },
            "additionalProperties": false,
        }),
    )
}

fn text<'a>(arguments: &'a Json, key: &str) -> Option<&'a str> {
    arguments
        .get(key)
        .and_then(Json::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn clipped(value: &str, limit: usize) -> String {
    let flat = value.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(limit) {
        Some((index, _)) => format!("{}…", &flat[..index]),
        None => flat,
    }
}

pub(crate) fn open_tool(
    arguments: &Json,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let tool = text(arguments, "tool").unwrap_or_default();
    if !APP_TOOLS.contains(&tool) {
        return Err(format!("open_tool takes one of: {}.", APP_TOOLS.join(", ")));
    }
    let table = text(arguments, "table")
        .filter(|table| !table.chars().any(char::is_control))
        .map(|table| SharedString::from(table.to_string()));
    let (action, opened): (Box<dyn Action>, &str) = if tool == "new_connection" {
        (Box::new(NewConnection), "the new connection form")
    } else {
        let target = resolve(text(arguments, "connection"), env, cx)?;
        let connection = Some(target.id);
        match tool {
            "transfer" => (
                Box::new(TransferData { connection, table }),
                "the Transfer tab",
            ),
            "import_data" => (
                Box::new(ImportData { connection, table }),
                "the import tab; the user picks the file there",
            ),
            "compare_schemas" => (
                Box::new(CompareSchemas { connection }),
                "the Compare schemas tab; the user picks the other connection and presses Compare",
            ),
            "backup" => (
                Box::new(BackupDatabase { connection }),
                "the Backup tab; the user chooses where to save",
            ),
            "server_activity" => (
                Box::new(ServerActivity { connection }),
                "the Server activity tab",
            ),
            "roles" if target.driver == DriverKind::Postgres => (
                Box::new(ManageRoles {
                    connection: target.id,
                }),
                "the Roles tab",
            ),
            "roles" => {
                return Err(String::from(
                    "The Roles tab is for PostgreSQL. For this engine, write the GRANT or CREATE USER statement and run it with write_query.",
                ));
            }
            _ => (
                Box::new(EditConnection {
                    connection: target.id,
                }),
                "the connection's settings",
            ),
        }
    };
    let zoomed = env.zoomed;
    cx.update_window(env.window, |_, window, cx| {
        if zoomed {
            window.dispatch_action(ToggleAssistantFullscreen.boxed_clone(), cx);
        }
        window.dispatch_action(action, cx);
    })
    .map_err(|_| String::from(t("The Cryo window is not available.")))?;
    Ok(ToolRun::text(format!(
        "Opened {opened}. Tell the user what to do there in one sentence; don't claim the work is done."
    )))
}

pub(crate) fn save_query(
    arguments: &Json,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let name = text(arguments, "name").ok_or("save_query needs a name.")?;
    let sql = text(arguments, "sql").ok_or("save_query needs the sql to save.")?;
    if name.chars().any(char::is_control) {
        return Err(String::from("The name can't have line breaks."));
    }
    let name = clipped(name, NAME_CHARS);
    let folder = text(arguments, "folder")
        .filter(|folder| !folder.chars().any(char::is_control))
        .map_or_else(
            || String::from(session::DEFAULT_SAVED_FOLDER),
            |folder| clipped(folder, NAME_CHARS),
        );
    let connection = resolve(None, env, cx).ok().map(|target| target.id);
    let query = SavedQuery {
        id: 0,
        folder: Arc::from(folder.as_str()),
        name: Arc::from(name.as_str()),
        description: Arc::from(clipped(
            text(arguments, "description").unwrap_or_default(),
            240,
        )),
        statement: Arc::from(sql),
        connection,
        tags: Vec::new(),
        shared: false,
        starred: false,
        owner: Arc::from(t("You")),
        updated: Arc::from("now"),
        updated_at: session::now_unix(),
    };
    cx.update(|cx| {
        let store = SavedQueryStore::try_global(cx)?;
        Some(store.update(cx, |store, cx| {
            store.create_folder(&folder, cx);
            store.save(query, cx)
        }))
    })
    .map_err(|_| closed())?
    .ok_or_else(|| String::from("Saved queries are not available."))?;
    Ok(ToolRun::text(format!(
        "Saved as “{name}” in Saved queries › {folder}."
    )))
}

pub(crate) fn search_history(
    arguments: &Json,
    env: &ToolEnv,
    cx: &mut AsyncApp,
) -> Result<ToolRun, String> {
    let words: Vec<String> = text(arguments, "text")
        .map(|text| {
            text.to_lowercase()
                .split_whitespace()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let limit = arguments
        .get("limit")
        .and_then(Json::as_u64)
        .map_or(HISTORY_DEFAULT, |limit| limit as usize)
        .clamp(1, HISTORY_MAX);
    let connection = match text(arguments, "connection") {
        Some(argument) => Some(resolve(Some(argument), env, cx)?.id),
        None => None,
    };
    let lines = cx
        .update(|cx| {
            let store = HistoryStore::try_global(cx)?;
            let store = store.read(cx);
            let mut found: Vec<&domain::HistoryEntry> = store
                .entries()
                .iter()
                .filter(|entry| connection.is_none_or(|id| entry.connection == id))
                .filter(|entry| {
                    let statement =
                        session::sql_text::redact_secrets(&entry.statement).to_lowercase();
                    words.iter().all(|word| statement.contains(word))
                })
                .collect();
            found.sort_by_key(|entry| std::cmp::Reverse(entry.started_at));
            Some(
                found
                    .into_iter()
                    .take(limit)
                    .map(|entry| {
                        let outcome = match &entry.error {
                            Some(_) => String::from("failed"),
                            None => match entry.rows {
                                Some(rows) => format!("{rows} rows"),
                                None => String::from("ok"),
                            },
                        };
                        format!(
                            "- [{} · connection #{} · {} ms · {outcome}] {}",
                            entry.time,
                            entry.connection.0,
                            entry.duration_ms,
                            clipped(
                                &session::sql_text::redact_secrets(&entry.statement),
                                STATEMENT_CHARS,
                            )
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .map_err(|_| closed())?
        .ok_or_else(|| String::from("Query history is not available."))?;
    if lines.is_empty() {
        return Ok(ToolRun::text(
            "No statement in the history matches. Don't guess what it was; ask the user.",
        ));
    }
    Ok(ToolRun::text(lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_list_every_app_tool_and_stay_short() {
        let spec = open_tool_spec();
        let listed = spec.parameters["properties"]["tool"]["enum"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(listed, APP_TOOLS.len());
        for tool in APP_TOOLS {
            assert!(spec.description.contains(tool), "{tool}");
        }
        assert!(spec.description.len() < 700);
        assert!(save_query_spec().description.len() < 200);
        assert!(search_history_spec().description.len() < 200);
        assert_eq!(clipped("a  b\n c", 10), "a b c");
        assert_eq!(clipped("abcdef", 3), "abc…");
    }
}
