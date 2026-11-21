use domain::Value;
use serde_json::{Value as Json, json};
use storage::{Storage, StoredConnection};

use crate::{
    args::{ConnectionAction, TargetArgs},
    commands::{bounded, connect},
    error::CliError,
    output::{Grid, Printer, optional, text},
    target::{find_connection, resolve, saved_connections},
};

pub fn run(
    action: Option<&ConnectionAction>,
    storage: &Storage,
    printer: &Printer,
    target: &TargetArgs,
) -> Result<(), CliError> {
    match action {
        None | Some(ConnectionAction::List) => list(storage, printer),
        Some(ConnectionAction::Show { name }) => show(storage, printer, name),
        Some(ConnectionAction::Test { name }) => {
            let args = TargetArgs {
                connection: Some(name.clone()),
                url: None,
                file: None,
                ..target.clone()
            };
            test(&args, storage, printer)
        }
        Some(ConnectionAction::Add {
            name,
            fields,
            password,
        }) => crate::commands::manage::add(storage, printer, name, fields, target, password),
        Some(ConnectionAction::Edit {
            name,
            rename,
            fields,
            password,
        }) => crate::commands::manage::edit(
            storage,
            printer,
            name,
            rename.as_deref(),
            fields,
            target,
            password,
        ),
        Some(ConnectionAction::Remove { name }) => {
            crate::commands::manage::remove(storage, printer, name)
        }
        Some(ConnectionAction::Default { name }) => {
            crate::commands::manage::set_default(storage, printer, name.as_deref())
        }
    }
}

fn place(connection: &StoredConnection) -> String {
    if !connection.file.is_empty() {
        return connection.file.clone();
    }
    if !connection.url.is_empty() {
        return redact_url(&connection.url);
    }
    match connection.port {
        Some(port) if !connection.host.is_empty() => format!("{}:{port}", connection.host),
        _ => connection.host.clone(),
    }
}

fn redact_url(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_string();
    };
    let query_start = rest.find(['?', '#']).unwrap_or(rest.len());
    let (base, query) = rest.split_at(query_start);
    let base = match base.rfind('@') {
        Some(at) => {
            let user = base[..at].split(':').next().unwrap_or_default();
            format!("{user}@{}", &base[at + 1..])
        }
        None => base.to_string(),
    };
    format!("{scheme}://{base}{}", redact_query(query))
}

fn redact_query(query: &str) -> String {
    let Some(params) = query.strip_prefix('?') else {
        return query.to_string();
    };
    let (params, fragment) = match params.split_once('#') {
        Some((params, fragment)) => (params, format!("#{fragment}")),
        None => (params, String::new()),
    };
    let redacted: Vec<String> = params
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((key, _)) if secret_key(key) => format!("{key}=***"),
            _ => pair.to_string(),
        })
        .collect();
    format!("?{}{fragment}", redacted.join("&"))
}

fn secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["pass", "pwd", "secret", "token", "key", "credential"]
        .iter()
        .any(|word| key.contains(word))
}

fn connection_json(connection: &StoredConnection) -> Json {
    json!({
        "id": connection.id,
        "name": connection.name,
        "driver": connection.driver,
        "environment": connection.environment,
        "host": (!connection.host.is_empty()).then_some(&connection.host),
        "port": connection.port,
        "user": (!connection.user.is_empty()).then_some(&connection.user),
        "database": (!connection.database.is_empty()).then_some(&connection.database),
        "file": (!connection.file.is_empty()).then_some(&connection.file),
        "url": (!connection.url.is_empty()).then(|| redact_url(&connection.url)),
        "read_only": connection.read_only,
        "group": connection.group,
        "tags": connection.tags,
    })
}

fn list(storage: &Storage, printer: &Printer) -> Result<(), CliError> {
    let connections = saved_connections(storage)?;
    if printer.is_json() {
        let all: Vec<Json> = connections.iter().map(connection_json).collect();
        return printer.ok(json!({ "connections": all }));
    }
    if connections.is_empty() && !printer.is_structured() {
        printer.note("No saved connections yet. Add one in the Cryo app, or use --url / --file.");
        return Ok(());
    }
    let mut grid = Grid::new(&[
        "id",
        "name",
        "driver",
        "where",
        "database",
        "env",
        "read-only",
    ]);
    for connection in &connections {
        grid.push(vec![
            Value::Int(i64::from(connection.id)),
            text(connection.name.as_str()),
            text(connection.driver.as_str()),
            text(place(connection)),
            optional((!connection.database.is_empty()).then_some(connection.database.as_str())),
            text(connection.environment.as_str()),
            Value::Bool(connection.read_only),
        ]);
    }
    printer.grid(&grid)
}

fn show(storage: &Storage, printer: &Printer, name: &str) -> Result<(), CliError> {
    let connections = saved_connections(storage)?;
    let connection = find_connection(&connections, name)?;
    let body = connection_json(connection);
    if printer.is_json() {
        return printer.ok(json!({ "connection": body }));
    }
    let mut grid = Grid::new(&["field", "value"]);
    if let Json::Object(fields) = body {
        for (key, value) in fields {
            let shown = match value {
                Json::Null => continue,
                Json::String(text) if text.is_empty() => continue,
                Json::Array(items) if items.is_empty() => continue,
                Json::String(text) => text,
                other => other.to_string(),
            };
            grid.push(vec![text(key), text(shown)]);
        }
    }
    printer.grid(&grid)
}

fn test(args: &TargetArgs, storage: &Storage, printer: &Printer) -> Result<(), CliError> {
    let target = resolve(args, storage)?;
    let client = connect(&target)?;
    let latency = bounded(target.timeout, client.ping());
    let version = bounded(target.timeout, client.server_version());
    let warning = client.tunnel_warning().map(str::to_string);
    crate::commands::release(&client);
    let latency = latency?;
    let version = version
        .map(|version| version.to_string())
        .unwrap_or_default();
    let millis = latency.as_secs_f64() * 1000.0;
    if printer.is_json() {
        return printer.ok(json!({
            "connection": target.label,
            "driver": target.driver().name(),
            "server_version": (!version.is_empty()).then_some(&version),
            "latency_ms": (millis * 10.0).round() / 10.0,
            "read_only": target.read_only,
            "warning": warning,
        }));
    }
    let mut line = format!(
        "✓ {} · {}",
        target.label,
        crate::commands::version_label(target.driver(), &version)
    );
    line.push_str(&format!(" · {millis:.1} ms"));
    printer.line(&line)?;
    if let Some(warning) = warning {
        printer.note(&warning);
    }
    Ok(())
}

pub fn ping(args: &TargetArgs, storage: &Storage, printer: &Printer) -> Result<(), CliError> {
    test(args, storage, printer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_never_show_passwords() {
        assert_eq!(
            redact_url("postgres://me:secret@db.local:5432/app?sslmode=require"),
            "postgres://me@db.local:5432/app?sslmode=require"
        );
        assert_eq!(redact_url("mysql://db.local/app"), "mysql://db.local/app");
        assert_eq!(
            redact_url("postgres://me:pa/ss@db/app"),
            "postgres://me@db/app"
        );
        assert_eq!(
            redact_url("clickhouse://db:8123/app?user=me&password=x&sslkey=k#top"),
            "clickhouse://db:8123/app?user=me&password=***&sslkey=***#top"
        );
    }
}
