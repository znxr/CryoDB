use std::{path::Path, time::Duration};

use db::{ConnectParams, DEFAULT_CONNECT_TIMEOUT};
use domain::{ConnectionProfile, DriverKind};
use engine::{
    edits::browses_by_database,
    mapping::{connect_params, needs_password, profile_from_stored},
};
use storage::{SecretKey, Storage, StoredConnection};

use crate::{
    args::TargetArgs,
    error::{CliError, Kind},
};

pub const CONNECTION_ENV: &str = "CRYO_CONNECTION";
pub const PASSWORD_ENV: &str = "CRYO_PASSWORD";

pub struct Target {
    pub label: String,
    pub connection_id: Option<u32>,
    pub params: ConnectParams,
    pub database: Option<String>,
    pub read_only: bool,
    pub timeout: Option<Duration>,
}

impl Target {
    pub fn driver(&self) -> DriverKind {
        self.params.driver
    }
}

pub fn saved_connections(storage: &Storage) -> Result<Vec<StoredConnection>, CliError> {
    let loaded = storage.load_connections();
    if let Some(issue) = loaded.issue
        && loaded.value.is_empty()
    {
        return Err(CliError::general(format!(
            "Cryo could not read its saved connections: {issue}"
        )));
    }
    Ok(loaded.value.connections().to_vec())
}

pub fn find_connection<'a>(
    connections: &'a [StoredConnection],
    query: &str,
) -> Result<&'a StoredConnection, CliError> {
    let query = query.trim();
    if let Ok(id) = query.parse::<u32>() {
        return connections
            .iter()
            .find(|connection| connection.id == id)
            .or_else(|| {
                connections
                    .iter()
                    .find(|connection| connection.name.eq_ignore_ascii_case(query))
            })
            .ok_or_else(|| {
                CliError::not_found(format!("No saved connection has id {id}."))
                    .with_hint("Run `cryo connections` to see them.")
            });
    }
    if let Some(found) = connections
        .iter()
        .find(|connection| connection.name == query)
    {
        return Ok(found);
    }
    let lower = query.to_lowercase();
    let exact: Vec<_> = connections
        .iter()
        .filter(|connection| connection.name.to_lowercase() == lower)
        .collect();
    if let [found] = exact.as_slice() {
        return Ok(found);
    }
    let partial: Vec<_> = connections
        .iter()
        .filter(|connection| connection.name.to_lowercase().contains(&lower))
        .collect();
    match partial.as_slice() {
        [found] => Ok(found),
        [] => Err(
            CliError::not_found(format!("No saved connection matches \"{query}\"."))
                .with_hint("Run `cryo connections` to see them, or connect with --url or --file."),
        ),
        many => {
            let names: Vec<_> = many
                .iter()
                .map(|connection| format!("{} (id {})", connection.name, connection.id))
                .collect();
            Err(CliError::usage(format!(
                "\"{query}\" matches several connections: {}.",
                names.join(", ")
            ))
            .with_hint("Use the full name or the id."))
        }
    }
}

pub fn resolve(args: &TargetArgs, storage: &Storage) -> Result<Target, CliError> {
    let sources = [
        args.connection.is_some(),
        args.url.is_some(),
        args.file.is_some(),
    ]
    .iter()
    .filter(|set| **set)
    .count();
    if sources > 1 {
        return Err(CliError::usage(
            "Use only one of --connection, --url and --file.",
        ));
    }
    let timeout = args.timeout.map(Duration::from_secs);
    let connect_timeout = timeout
        .map(|limit| limit.min(DEFAULT_CONNECT_TIMEOUT))
        .unwrap_or(DEFAULT_CONNECT_TIMEOUT);
    let mut target = if let Some(url) = &args.url {
        from_url(url, args.read_only)?
    } else if let Some(file) = &args.file {
        from_file(file, args.read_only)?
    } else if let Some(name) = args.connection.clone() {
        from_saved(&name, storage, args.read_only, connect_timeout)?
    } else {
        return Err(CliError::usage("No connection given.").with_hint(
            "Pick one with -c NAME (`cryo connections` lists them), --url URL or --file PATH. \
             CRYO_CONNECTION sets a default.",
        ));
    };
    if let Some(limit) = timeout {
        target.params.connect_timeout = target.params.connect_timeout.min(limit);
    }
    target.timeout = timeout;
    if let Some(database) = args
        .database
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        if browses_by_database(target.driver()) {
            target.database = Some(database.to_string());
        } else {
            target.params.database = Some(database.to_string());
        }
    } else if browses_by_database(target.driver()) {
        target.database = target.params.database.clone();
    }
    if target.params.password.is_none()
        && let Ok(password) = std::env::var(PASSWORD_ENV)
        && !password.is_empty()
    {
        target.params.password = Some(password);
    }
    Ok(target)
}

fn from_url(url: &str, read_only: bool) -> Result<Target, CliError> {
    let url = url.trim();
    let mut params = ConnectParams::from_url(url).map_err(|error| {
        let detail = error
            .to_string()
            .replace(url, &crate::url_text::redact(url));
        CliError::usage(format!("The URL could not be read: {detail}"))
            .with_hint("Example: postgres://user@localhost:5432/app")
    })?;
    params.read_only = read_only;
    Ok(Target {
        label: params.endpoint(),
        connection_id: None,
        params,
        database: None,
        read_only,
        timeout: None,
    })
}

fn from_file(path: &Path, read_only: bool) -> Result<Target, CliError> {
    if !path.is_file() {
        return Err(CliError::not_found(format!(
            "{} does not exist.",
            path.display()
        )));
    }
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let mut params = match extension.as_deref() {
        Some("duckdb" | "ddb") => ConnectParams::duckdb(path),
        _ => ConnectParams::sqlite(path),
    };
    params.read_only = read_only;
    Ok(Target {
        label: path.display().to_string(),
        connection_id: None,
        params,
        database: None,
        read_only,
        timeout: None,
    })
}

fn from_saved(
    name: &str,
    storage: &Storage,
    read_only: bool,
    connect_timeout: Duration,
) -> Result<Target, CliError> {
    let connections = saved_connections(storage)?;
    let stored = find_connection(&connections, name)?;
    let profile = profile_from_stored(stored).ok_or_else(|| {
        CliError::general(format!(
            "\"{}\" uses a driver this version of Cryo does not know ({}).",
            stored.name, stored.driver
        ))
    })?;
    let read_only = read_only || profile.read_only;
    let mut params = connect_params(&profile, read_only, connect_timeout)
        .map_err(|error| CliError::new(Kind::Connection, error.to_string()))?;
    fill_secrets(&mut params, &profile, stored.id, storage);
    Ok(Target {
        label: stored.name.clone(),
        connection_id: Some(stored.id),
        params,
        database: None,
        read_only,
        timeout: None,
    })
}

fn fill_secrets(
    params: &mut ConnectParams,
    profile: &ConnectionProfile,
    id: u32,
    storage: &Storage,
) {
    if needs_password(profile) && params.password.is_none() {
        params.password = storage.secret(&SecretKey::Connection(id)).ok().flatten();
    }
    if let Some(ssh) = params.ssh.as_mut()
        && ssh.secret.is_none()
    {
        ssh.secret = storage.secret(&SecretKey::Ssh(id)).ok().flatten();
    }
}
