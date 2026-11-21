pub mod ask;
pub mod catalog;
pub mod connections;
pub mod context;
pub mod docs;
pub mod doctor;
pub mod dump;
pub mod history;
pub mod manage;
pub mod mcp;
pub mod query;
pub mod server;
pub mod shell;
pub mod sqlfiles;

use std::{future::Future, time::Duration};

use db::{Client, DbError};
use domain::{ObjectKind, SchemaObject};

use crate::{error::CliError, target::Target};

static SHARED: std::sync::Mutex<Option<Client>> = std::sync::Mutex::new(None);

pub fn share(client: Option<Client>) {
    let previous = match SHARED.lock() {
        Ok(mut shared) => std::mem::replace(&mut *shared, client),
        Err(_) => None,
    };
    if let Some(previous) = previous {
        runtime::block_on(previous.close());
    }
}

fn shared() -> Option<Client> {
    SHARED.lock().ok().and_then(|shared| shared.clone())
}

pub fn connect(target: &Target) -> Result<Client, CliError> {
    if let Some(client) = shared() {
        return Ok(client);
    }
    runtime::block_on(Client::connect(target.params.clone())).map_err(CliError::connect)
}

pub fn release(client: &Client) {
    if shared().is_none() {
        runtime::block_on(client.close());
    }
}

pub fn bounded<T>(
    timeout: Option<Duration>,
    work: impl Future<Output = Result<T, DbError>>,
) -> Result<T, CliError> {
    runtime::block_on(limited(timeout, work))
}

pub async fn limited<T>(
    timeout: Option<Duration>,
    work: impl Future<Output = Result<T, DbError>>,
) -> Result<T, CliError> {
    match timeout {
        Some(limit) => match tokio::time::timeout(limit, work).await {
            Ok(result) => result.map_err(|error| CliError::query(&error)),
            Err(_) => Err(CliError::timeout(limit.as_secs())),
        },
        None => work.await.map_err(|error| CliError::query(&error)),
    }
}

pub struct Relation<'a> {
    pub schema: Option<&'a str>,
    pub object: &'a SchemaObject,
}

pub fn relations(objects: &[SchemaObject]) -> Vec<Relation<'_>> {
    let mut out = Vec::new();
    walk(objects, None, &mut out);
    out
}

fn walk<'a>(objects: &'a [SchemaObject], schema: Option<&'a str>, out: &mut Vec<Relation<'a>>) {
    for object in objects {
        match object.kind {
            ObjectKind::Database | ObjectKind::Schema => {
                walk(&object.children, Some(object.name.as_ref()), out)
            }
            ObjectKind::Group => walk(&object.children, schema, out),
            kind if kind.is_queryable() => out.push(Relation { schema, object }),
            _ => {}
        }
    }
}

pub fn kind_label(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::View => "view",
        ObjectKind::MaterializedView => "materialized view",
        ObjectKind::Collection => "collection",
        ObjectKind::Key => "key",
        _ => "table",
    }
}

pub fn version_label(driver: domain::DriverKind, version: &str) -> String {
    let name = driver.name();
    match version.trim() {
        "" => name.to_string(),
        version if version.to_lowercase().starts_with(&name.to_lowercase()) => version.to_string(),
        version => format!("{name} {version}"),
    }
}
